//! The WGSL sources. Each pipeline's module is one of these with
//! [`SHROUD_WGSL`] appended, so every pass darkens by the same shroud:
//!
//! - [`SHADER`]: terrain, roads, boxes and the water sheet;
//! - [`MODEL_SHADER`]: W3D models (two texture stages, bones, house colour,
//!   heat vision), volume shadows and full-screen fills;
//! - [`SPRITE_SHADER`]: particles, decals and standing water.

/// The shroud's lookup, shared by every shader: the level at a world
/// point, the shroud texture's texels centred on the partition cells.
pub(super) const SHROUD_WGSL: &str = r"
fn shroud_at(world: vec3<f32>, params: vec4<f32>) -> f32 {
    let level = textureSampleLevel(shroud_texture, shroud_sampler, world.xy * params.xy, 0.0).r;
    return select(1.0, level, params.z > 0.5);
}
";

pub(super) const SHADER: &str = r"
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
pub(super) const MODEL_SHADER: &str = r"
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
pub(super) const SPRITE_SHADER: &str = r"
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
