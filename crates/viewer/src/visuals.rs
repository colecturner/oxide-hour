//! What `W3DModelDraw` and the shadow managers add to a drawn object, and
//! the weapon draws between objects:
//!
//! - Muzzle flashes (`handleClientRecoil`): a barrel's flash sub-object
//!   shows from its fire while the barrel's recoil is starting, one frame
//!   without a recoil bone; the draw collapses the flash's bone otherwise.
//! - Shadows by the template's `ShadowType`: decals (`SHADOW_DECAL`,
//!   `SHADOW_ALPHA_DECAL`, `SHADOW_ADDITIVE_DECAL`) as
//!   `W3DProjectedShadowManager::queueDecal` lays them, `ShadowSizeX/Y` and
//!   the offsets about the object, turned with it; volume shadows'
//!   casters for [`crate::shadow`].
//! - Tracers (`W3DTracerDraw`), lasers (`W3DLaserDraw`) and projectile streams
//!   (`W3DProjectileStreamDraw`) as camera-facing bands.

use crate::effects::Tracer;
use crate::models::{ModelLibrary, Rows};
use crate::render3d::{Decal, DecalBlend, DecalVertex, Streak};
use crate::shadow::Caster;
use oxide_hour_data::module::{
    ModelConditionInfo, ModuleData, W3DModelDrawModuleData, W3DProjectileStreamDrawModuleData,
};
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{
    NewObjectContext, Object, ObjectId, ObjectList, LAYER_GROUND, OBJECT_STATUS_DESTROYED,
};
use std::collections::HashMap;

/// `ShadowType` bits (`TheShadowNames`).
const SHADOW_DECAL: u8 = 0x01;
const SHADOW_VOLUME: u8 = 0x02;
const SHADOW_ALPHA_DECAL: u8 = 0x20;
const SHADOW_ADDITIVE_DECAL: u8 = 0x40;

/// `MAX_PROJECTILE_STREAM`.
const MAX_PROJECTILE_STREAM: usize = 20;

/// The frames a fired barrel's flash shows: `handleClientRecoil` hides it
/// once the recoil leaves `RECOIL_START` (at the maximum shift or when the
/// rate is tiny), or at once without a recoil bone.
fn flash_frames(info: &ModelConditionInfo, data: &W3DModelDrawModuleData, slot: usize) -> u32 {
    if info.weapon_recoil_bone[slot].is_empty() {
        return 1;
    }
    let (mut shift, mut rate) = (0.0f32, data.initial_recoil);
    for n in 1..=30 {
        shift += rate;
        rate *= data.recoil_damping;
        if shift >= data.max_recoil || rate.abs() < 0.01 {
            return n;
        }
    }
    30
}

/// The muzzle flashes a state names that the draw cannot show or hide:
/// `(slot, name, why)`, for the build sweep. A name with no first-barrel
/// bone or sub-object ([`ModelLibrary::weapon_bone`]) never shows; a bone
/// the model builds no collapsible flash on cannot be shown either.
pub fn flash_misses(
    library: &ModelLibrary,
    model: u32,
    info: &ModelConditionInfo,
) -> Vec<(usize, Vec<u8>, &'static str)> {
    let mut out = Vec::new();
    for (slot, name) in info.weapon_muzzle_flash.iter().enumerate() {
        if name.is_empty() {
            continue;
        }
        match library.weapon_bone(model, name, 1) {
            None => out.push((slot, name.clone(), "no bone")),
            Some(bone) => {
                if !library.muzzles(model).iter().any(|(b, _)| *b == bone) {
                    out.push((slot, name.clone(), "no flash mesh on its bone"));
                }
            }
        }
    }
    out
}

/// The barrel (from 0) the weapon last fired: `privateFireWeapon` moves
/// to the next barrel once a barrel's `ShotsPerBarrel` are spent, so a
/// full count means the shot came from the one before.
pub fn fired_barrel(w: &oxide_hour_logic::weapon::Weapon, ctx: &NewObjectContext<'_>) -> usize {
    let per = ctx
        .weapons
        .get(w.template)
        .map_or(1, |t| t.shots_per_barrel);
    if w.cur_barrel > 0 && w.num_shots_for_cur_barrel == per {
        w.cur_barrel - 1
    } else {
        w.cur_barrel
    }
}

/// Collapses the bones of the model's hidden muzzle flashes in the posed
/// `palette` (from `bone_base`): all but each weapon's barrel that fired
/// within its flash frames.
#[allow(clippy::too_many_arguments)]
pub fn collapse_muzzles(
    palette: &mut [Rows],
    bone_base: usize,
    library: &ModelLibrary,
    model: u32,
    info: Option<&ModelConditionInfo>,
    data: Option<&W3DModelDrawModuleData>,
    object: &Object,
    ctx: &NewObjectContext<'_>,
) {
    let frame = ctx.frame;
    let muzzles = library.muzzles(model);
    if muzzles.is_empty() {
        return;
    }
    let mut shown = Vec::new();
    if let (Some(info), Some(data)) = (info, data) {
        for slot in 0..3 {
            let name = &info.weapon_muzzle_flash[slot];
            let Some(w) = object.weapon_set.weapons[slot].as_ref() else {
                continue;
            };
            // The frame drawn after the logic's frame N reads N + 1: the
            // fire's own draw is age 0.
            if name.is_empty() || w.last_fire_frame == 0 || frame <= w.last_fire_frame {
                continue;
            }
            if frame - w.last_fire_frame > flash_frames(info, data, slot) {
                continue;
            }
            if let Some(bone) = library.weapon_bone(model, name, fired_barrel(w, ctx) + 1) {
                shown.push(bone);
            }
        }
    }
    for (bone, _) in muzzles {
        if !shown.contains(bone) {
            if let Some(rows) = palette.get_mut(bone_base + bone) {
                *rows = [[0.0; 4]; 3];
            }
        }
    }
}

/// The decal textures and stream textures, loaded on the logic side.
#[derive(Default)]
pub struct VisualTextures {
    /// Each template's shadow decal texture.
    decals: HashMap<usize, Option<u32>>,
    by_name: HashMap<Vec<u8>, Option<u32>>,
}

impl VisualTextures {
    /// Loads what the frame's objects need.
    pub fn load(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        fs: &mut oxide_hour_formats::vfs::FileSystem,
        library: &mut ModelLibrary,
    ) {
        for &i in &list.registered {
            let o = &list.objects[i];
            let t = &ctx.things.templates[o.template];
            if t.shadow_type & (SHADOW_DECAL | SHADOW_ALPHA_DECAL | SHADOW_ADDITIVE_DECAL) != 0
                && !self.decals.contains_key(&o.template)
            {
                let mut name = t.shadow_texture.clone();
                name.extend_from_slice(b".tga");
                let id = library.texture(fs, &name);
                self.decals.insert(o.template, id);
            }
            if o.modules
                .iter()
                .any(|m| matches!(m.state, ModuleState::ProjectileStream(_)))
            {
                if let Some(d) = stream_data(ctx, o.template) {
                    if !self.by_name.contains_key(&d.texture_name) {
                        let id = library.texture(fs, &d.texture_name);
                        self.by_name.insert(d.texture_name.clone(), id);
                    }
                }
            }
        }
    }
}

fn stream_data<'a>(
    ctx: &'a NewObjectContext<'_>,
    template: usize,
) -> Option<&'a W3DProjectileStreamDrawModuleData> {
    ctx.things.templates[template]
        .draw_modules
        .iter()
        .find_map(|n| match &ctx.things.module_data[n.data].data {
            ModuleData::W3DProjectileStreamDraw(d) => Some(d),
            _ => None,
        })
}

/// A `W3DProjectedShadow` decal as `queueDecal` lays it: where it is,
/// which way its texture runs, and its stretch factors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectedDecal {
    /// The caster's position; only x and y count (`objPos.Z = 0`).
    pub position: [f32; 2],
    /// The x and y of the caster's transform's x axis (`Get_X_Vector`),
    /// with its y axis' for when that is zero; none uses the default
    /// orientation (`Rotate_Z(m_localAngle)`, the angle always 0 here).
    pub axes: Option<([f32; 2], [f32; 2])>,
    /// `m_decalSizeX/Y` and their reciprocals `m_oowDecalSizeX/Y`.
    pub size: [f32; 2],
    pub oow_size: [f32; 2],
    /// `m_decalOffsetU/V`.
    pub offset: [f32; 2],
    /// A bridge layer's height under the caster plus
    /// `BRIDGE_OFFSET_FACTOR`, 0 on the ground.
    pub layer_height: f32,
}

/// `BRIDGE_OFFSET_FACTOR`.
const BRIDGE_OFFSET_FACTOR: f32 = 1.5;
/// `queueDecal`'s limit on a decal's vertices along each axis.
const MAX_DECAL_SPAN: i32 = 104;

/// `W3DProjectedShadowManager::queueDecal`: the height map's vertices
/// under the decal's box, each given the texture coordinates of its
/// distance from the caster along the decal's axes, and the cells between
/// them split as the terrain splits them (`getFlipState`). The draw
/// window (`drawStartX`..`drawEdgeX`) is the whole map here.
pub fn queue_decal(
    map: &oxide_hour_map::height_map::WorldHeightMap,
    shadow: &ProjectedDecal,
    texture: Option<u32>,
    blend: DecalBlend,
) -> Option<Decal> {
    use oxide_hour_map::height_map::MAP_HEIGHT_SCALE;
    use oxide_hour_viewer::MAP_XY_FACTOR;
    let map_scale_inv = 1.0 / MAP_XY_FACTOR;
    let border = map.border_size;
    let [px, py] = shadow.position;
    let (u, v) = match shadow.axes {
        None => ([1.0f32, 0.0], [0.0f32, -1.0]),
        Some((x, y)) => {
            let length = (x[0] * x[0] + x[1] * x[1]).sqrt();
            if length != 0.0 {
                let u = [x[0] * (1.0 / length), x[1] * (1.0 / length)];
                // `Rotate_Z(-1, 0)`: a quarter turn clockwise.
                (u, [u[1], -u[0]])
            } else {
                let length = (y[0] * y[0] + y[1] * y[1]).sqrt();
                let v = if length != 0.0 {
                    [y[0] * (1.0 / length), y[1] * (1.0 / length)]
                } else {
                    [0.0, -1.0]
                };
                // `Rotate_Z(1, 0)`: a quarter turn anticlockwise.
                ([-v[1], v[0]], v)
            }
        }
    };
    let [dx, dy] = shadow.size;
    let [off_u, off_v] = shadow.offset;
    let scale = |a: [f32; 2], k: f32| [a[0] * k, a[1] * k];
    let left_x = scale(u, -dx * (0.5 + off_u));
    let right_x = scale(u, dx * (0.5 - off_u));
    let top_y = scale(v, -dy * (0.5 + off_v));
    let bottom_y = scale(v, dy * (0.5 - off_v));
    let add = |a: [f32; 2], b: [f32; 2]| [a[0] + b[0], a[1] + b[1]];
    let corners = [
        add(left_x, top_y),
        add(right_x, top_y),
        add(right_x, bottom_y),
        add(left_x, bottom_y),
    ];
    let (mut min_x, mut max_x) = (corners[0][0], corners[0][0]);
    let (mut min_y, mut max_y) = (corners[0][1], corners[0][1]);
    for c in &corners[1..] {
        max_x = max_x.max(c[0]);
        min_x = min_x.min(c[0]);
        max_y = max_y.max(c[1]);
        min_y = min_y.min(c[1]);
    }
    let u = scale(u, shadow.oow_size[0]);
    let v = scale(v, shadow.oow_size[1]);
    let (u_offset, v_offset) = (off_u + 0.5, off_v + 0.5);

    let (draw_edge_x, draw_edge_y) = (map.width - 1, map.height - 1);
    let clamp = |n: i32, edge: i32| n.max(0).min(edge);
    let mut start_x = clamp(
        ((px + min_x) * map_scale_inv).floor() as i32 + border,
        draw_edge_x,
    );
    let mut end_x = clamp(
        ((px + max_x) * map_scale_inv).ceil() as i32 + border,
        draw_edge_x,
    );
    let mut start_y = clamp(
        ((py + min_y) * map_scale_inv).floor() as i32 + border,
        draw_edge_y,
    );
    let mut end_y = clamp(
        ((py + max_y) * map_scale_inv).ceil() as i32 + border,
        draw_edge_y,
    );
    let extra_x = (end_x - start_x + 1) - MAX_DECAL_SPAN;
    if extra_x > 0 {
        let at_start = (extra_x as f32 / 2.0).floor() as i32;
        start_x += at_start;
        end_x -= extra_x - at_start;
    }
    let extra_y = (end_y - start_y + 1) - MAX_DECAL_SPAN;
    if extra_y > 0 {
        let at_start = (extra_y as f32 / 2.0).floor() as i32;
        start_y += at_start;
        end_y -= extra_y - at_start;
    }
    if end_x - start_x < 1 || end_y - start_y < 1 {
        return None;
    }
    let vertex = |i: i32, j: i32| {
        let x = (i - border) as f32 * MAP_XY_FACTOR;
        let y = (j - border) as f32 * MAP_XY_FACTOR;
        let height = map.get_height(i, j) as f32 * MAP_HEIGHT_SCALE;
        let z = if shadow.layer_height != 0.0 {
            height.max(shadow.layer_height)
        } else {
            height + 0.01 * MAP_XY_FACTOR
        };
        let (rx, ry) = (x - px, y - py);
        DecalVertex {
            pos: [x, y, z],
            uv: [
                u[0] * rx + u[1] * ry + u_offset,
                v[0] * rx + v[1] * ry + v_offset,
            ],
            colour: [1.0; 4],
        }
    };
    let mut vertices = Vec::with_capacity(((end_x - start_x) * (end_y - start_y) * 6) as usize);
    for j in start_y..end_y {
        for k in start_x..end_x {
            let (a, b, c, d) = (
                vertex(k, j),
                vertex(k + 1, j),
                vertex(k, j + 1),
                vertex(k + 1, j + 1),
            );
            if crate::terrain3d::cell_flip(map, k, j) {
                vertices.extend_from_slice(&[b, c, a, b, d, c]);
            } else {
                vertices.extend_from_slice(&[a, d, c, a, b, d]);
            }
        }
    }
    Some(Decal {
        texture,
        blend,
        top_mip: true,
        vertices,
    })
}

/// An object's decal shadow (`W3DProjectedShadowManager::addShadow`'s
/// `SHADOW_DECAL`): `ShadowSizeX` by `ShadowSizeY`, or twice the model's
/// object-space box's extent (`Get_Obj_Space_Bounding_Box`), the v axis
/// reversed, shifted by the offsets; turned with the object, and raised
/// onto a bridge it stands on.
fn decal_shadow(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    o: &Object,
    rows: &Rows,
    texture: Option<u32>,
    extent: [f32; 3],
) -> Option<Decal> {
    let map = ctx.terrain?.height_map;
    let t = &ctx.things.templates[o.template];
    let blend = if t.shadow_type & SHADOW_ALPHA_DECAL != 0 {
        DecalBlend::Alpha
    } else if t.shadow_type & SHADOW_ADDITIVE_DECAL != 0 {
        DecalBlend::Additive
    } else {
        DecalBlend::Multiply
    };
    let oow_x = if t.shadow_size_x != 0.0 {
        1.0 / t.shadow_size_x
    } else {
        1.0 / (extent[0] * 2.0)
    };
    let oow_y = if t.shadow_size_y != 0.0 {
        -1.0 / t.shadow_size_y
    } else {
        -1.0 / (extent[1] * 2.0)
    };
    if !oow_x.is_finite() || !oow_y.is_finite() {
        return None;
    }
    let off_u = if t.shadow_offset_x != 0.0 {
        -t.shadow_offset_x * oow_x
    } else {
        0.0
    };
    let off_v = if t.shadow_offset_y != 0.0 {
        -t.shadow_offset_y * oow_y
    } else {
        0.0
    };
    // `robj->Get_Position()`.
    let p = [rows[0][3], rows[1][3], rows[2][3]];
    let layer_height = if o.layer != LAYER_GROUND {
        BRIDGE_OFFSET_FACTOR
            + oxide_hour_logic::ai::layer_height(list, ctx, p[0], p[1], o.layer).unwrap_or(0.0)
    } else {
        0.0
    };
    queue_decal(
        map,
        &ProjectedDecal {
            position: [p[0], p[1]],
            axes: Some(([rows[0][0], rows[1][0]], [rows[0][1], rows[1][1]])),
            size: [1.0 / oow_x, 1.0 / oow_y],
            oow_size: [oow_x, oow_y],
            offset: [off_u, off_v],
            layer_height,
        },
        texture,
        blend,
    )
}

/// Each drawn model's shadow (`W3DShadowManager::addShadow`): a decal per
/// object with a decal type, and a volume caster per model of one whose
/// type is exactly `SHADOW_VOLUME`. Any other type draws none here: no
/// template asks for `SHADOW_PROJECTION`'s rendered texture shadows.
pub fn shadows<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    models: &'a [crate::models::ModelInstance],
    owners: &[usize],
    textures: &VisualTextures,
    library: &crate::models::ModelLibrary,
) -> (Vec<Decal>, Vec<Caster<'a>>) {
    let mut decals = Vec::new();
    let mut casters = Vec::new();
    let mut last = None;
    let immobile = 1u128
        << oxide_hour_data::thing::KIND_OF_NAMES
            .iter()
            .position(|kind| *kind == "IMMOBILE")
            .expect("a KindOf name");
    for (m, &index) in models.iter().zip(owners) {
        let o = &list.objects[index];
        let t = &ctx.things.templates[o.template];
        // `Drawable::setShadowsEnabled(false)` from the logic.
        if oxide_hour_logic::slow_death::shadows_off(list, ctx, index) {
            last = Some(index);
            continue;
        }
        if t.shadow_type & (SHADOW_DECAL | SHADOW_ALPHA_DECAL | SHADOW_ADDITIVE_DECAL) != 0 {
            if last != Some(index) {
                let rows = crate::effects::object_rows(list, index);
                let texture = textures.decals.get(&o.template).copied().flatten();
                if texture.is_some() {
                    let (_, extent) = library.bounds(m.model);
                    decals.extend(decal_shadow(list, ctx, o, &rows, texture, extent));
                }
            }
        } else if t.shadow_type == SHADOW_VOLUME {
            casters.push(Caster {
                instance: m,
                size_x: t.shadow_size_x,
                immobile: t.kind_of & immobile != 0,
            });
        }
        last = Some(index);
    }
    (decals, casters)
}

/// The tracers as bands, at their opacity.
pub fn tracer_streaks(tracers: &[Tracer], out: &mut Vec<Streak>) {
    for t in tracers {
        let (a, b) = t.ends();
        out.push(Streak {
            a,
            b,
            width: t.width,
            colour: [
                t.colour[0],
                t.colour[1],
                t.colour[2],
                t.opacity.clamp(0.0, 1.0),
            ],
            texture: None,
            blend: DecalBlend::Alpha,
            v: [0.0, 1.0],
        });
    }
}

/// `W3DLaserDraw::doDrawModule`: each of `Segments` (raised along a cosine
/// arc of `ArcHeight` about the middle when there are several, overlapped
/// by `SegmentOverlapRatio` and kept 2 above the ground) as `NumBeams`
/// additive lines from the inner beam out, their width, and colour as the
/// constructor sets it (only the colour's step out is scaled by the inner
/// alpha; a single beam's colour is the inner one times its alpha). A
/// tiled texture repeats `length / width * aspect * TilingScalar` times
/// along the line, which scrolls at `ScrollRate` a second.
pub fn laser_streaks<'a>(
    lasers: impl Iterator<Item = &'a crate::effects::Laser>,
    ctx: &NewObjectContext<'_>,
    frame: u32,
    out: &mut Vec<Streak>,
    owners: &mut Vec<Option<ObjectId>>,
) {
    let components = |c: u32| {
        let at = |shift: u32| ((c >> shift) & 0xFF) as f32 / 255.0;
        [at(16), at(8), at(0), at(24)]
    };
    let ground = |x: f32, y: f32| ctx.terrain.map_or(0.0, |t| t.ground_height(x, y));
    for laser in lasers {
        let Some((_, d)) = crate::effects::laser_data(ctx, laser.template) else {
            continue;
        };
        let (inner, outer) = (components(d.inner_color), components(d.outer_color));
        let n = d.num_beams;
        let (s, e) = (laser.start, laser.end);
        let line = [0, 1, 2].map(|i| e[i] - s[i]);
        let length = (line[0] * line[0] + line[1] * line[1] + line[2] * line[2]).sqrt();
        let middle = [0, 1, 2].map(|i| (s[i] + e[i]) * 0.5);
        let half = length * 0.5;
        let scroll = (d.scroll_rate * frame as f32 / 30.0).rem_euclid(1.0);
        for segment in 0..d.segments {
            let (a, b) = if d.arc_height > 0.0 && d.segments > 1 {
                let mut r0 = segment as f32 / d.segments as f32;
                let mut r1 = (segment as f32 + 1.0) / d.segments as f32;
                if segment > 0 {
                    r0 -= d.segment_overlap_ratio;
                }
                if segment < d.segments - 1 {
                    r1 += d.segment_overlap_ratio;
                }
                let raised = |r: f32| {
                    let mut p = [0, 1, 2].map(|i| s[i] + line[i] * r);
                    let m = [0, 1, 2].map(|i| middle[i] - p[i]);
                    let dist = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt();
                    p[2] += (dist / half * std::f32::consts::PI * 0.5).cos() * d.arc_height;
                    p[2] = p[2].max(2.0 + ground(p[0], p[1]));
                    p
                };
                (raised(r0), raised(r1))
            } else {
                (s, e)
            };
            let seg = [0, 1, 2].map(|i| b[i] - a[i]);
            let seg_length = (seg[0] * seg[0] + seg[1] * seg[1] + seg[2] * seg[2]).sqrt();
            for i in (0..n).rev() {
                let (width, rgb) = if n == 1 {
                    (d.inner_beam_width, [0, 1, 2].map(|c| inner[c] * inner[3]))
                } else {
                    let scale = i as f32 / (n as f32 - 1.0);
                    (
                        d.inner_beam_width + scale * (d.outer_beam_width - d.inner_beam_width),
                        [0, 1, 2].map(|c| inner[c] + scale * (outer[c] - inner[c]) * inner[3]),
                    )
                };
                let width = width * laser.width_scale;
                let tile = if laser.texture.is_some() && d.tile && width > 0.0 {
                    seg_length / width * laser.aspect * d.tiling_scalar
                } else {
                    1.0
                };
                out.push(Streak {
                    a,
                    b,
                    width,
                    colour: [rgb[0], rgb[1], rgb[2], 1.0],
                    texture: laser.texture,
                    blend: DecalBlend::Additive,
                    v: [scroll, scroll + tile],
                });
                owners.push(Some(laser.object));
            }
        }
    }
}

/// `W3DProjectileStreamDraw::doDrawModule`: `getAllPoints`, from the first
/// valid projectile to the next free slot (a gone one breaks the line),
/// the last `MaxSegments` of them, each run of two or more as a textured
/// additive line `Width` wide, the texture tiled `TileFactor` times a
/// segment and scrolled at `ScrollRate`.
pub fn stream_streaks(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    textures: &VisualTextures,
    frame: u32,
    out: &mut Vec<Streak>,
    owners: &mut Vec<Option<ObjectId>>,
) {
    for &i in &list.registered {
        let o = &list.objects[i];
        if o.status & OBJECT_STATUS_DESTROYED != 0 {
            continue;
        }
        let Some(stream) = o.modules.iter().find_map(|m| match &m.state {
            ModuleState::ProjectileStream(s) => Some(s),
            _ => None,
        }) else {
            continue;
        };
        let Some(d) = stream_data(ctx, o.template) else {
            continue;
        };
        let mut points: Vec<Option<[f32; 3]>> = Vec::new();
        let mut at = stream.first_valid;
        while at != stream.next_free && points.len() < MAX_PROJECTILE_STREAM {
            points.push(
                list.find(stream.projectiles[at])
                    .map(|p| list.objects[p].position)
                    .filter(|p| *p != [0.0; 3]),
            );
            at = (at + 1) % MAX_PROJECTILE_STREAM;
        }
        let start = if d.max_segments > 0 {
            points.len().saturating_sub(d.max_segments as usize)
        } else {
            0
        };
        let texture = textures.by_name.get(&d.texture_name).copied().flatten();
        let scroll = d.scroll_rate * frame as f32 / 30.0;
        let tile = if d.tile_factor > 0.0 {
            d.tile_factor
        } else {
            1.0
        };
        for pair in points[start..].windows(2) {
            let (Some(a), Some(b)) = (pair[0], pair[1]) else {
                continue;
            };
            out.push(Streak {
                a,
                b,
                width: d.width.max(0.5),
                colour: [1.0; 4],
                texture,
                blend: DecalBlend::Additive,
                v: [scroll, scroll + tile],
            });
            owners.push(Some(o.id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flash_shows_one_frame_or_while_the_recoil_starts() {
        let data = W3DModelDrawModuleData::default();
        let mut info = ModelConditionInfo::default();
        assert_eq!(flash_frames(&info, &data, 0), 1);
        // 2, then 2.8, then 3.12 >= MaxRecoilDistance 3: settling on the third.
        info.weapon_recoil_bone[0] = b"barrel".to_vec();
        assert_eq!(flash_frames(&info, &data, 0), 3);
    }

    /// ShockWave's Ravage (Spec_ChinaTankBattleMaster, NVT80): its plain
    /// state names `PRIMARY TurretFX`, its Ramjet Shells state
    /// `USING_WEAPON_C` only a `TERTIARY MuzzleFX` the model lacks. In
    /// both, TURRETFX01 must be a collapsible flash, or the cannon's flash
    /// is drawn for as long as the tank stays in USING_WEAPON_C (the user
    /// saw it stuck at the barrel after the ramjet shot).
    #[test]
    #[cfg_attr(debug_assertions, ignore = "loads the installation")]
    fn the_ravage_hides_its_cannon_flash_in_its_ramjet_state() {
        let mod_set =
            oxide_hour_core::env::var_os("OXIDE_HOUR_MOD_DIR").is_some_and(|v| !v.is_empty());
        let Ok(paths) = oxide_hour_tools::headless::InstallPaths::from_env() else {
            eprintln!("skipped: set OXIDE_HOUR_INSTALL");
            return;
        };
        if !mod_set {
            eprintln!("skipped: set OXIDE_HOUR_MOD_DIR to ShockWave");
            return;
        }
        let mut fs = paths.open_file_system().expect("the game");
        let data = oxide_hour_tools::headless::load_game_data(&mut fs).expect("game data");
        let Some(t) = data.things.find_index(b"Spec_ChinaTankBattleMaster") else {
            eprintln!("skipped: not ShockWave (no Spec_ChinaTankBattleMaster)");
            return;
        };
        let mut library = ModelLibrary::new();
        let mut checked = 0;
        for module in 0..library.module_count(&data.things, t) {
            let Some(d) = library.module_data(t, module).cloned() else {
                continue;
            };
            for (i, s) in d.condition_states.iter().enumerate() {
                if !s.model_name.eq_ignore_ascii_case(b"NVT80") {
                    continue;
                }
                let state = crate::models::StateRef::State(i);
                let crate::models::Shown::Model(model) =
                    library.state_model(&mut fs, &data.things, t, module, state)
                else {
                    continue;
                };
                let flash = library
                    .skeleton(model)
                    .bone(b"TURRETFX01")
                    .expect("the bone");
                assert!(
                    library.muzzles(model).iter().any(|(b, _)| *b == flash),
                    "state {i} draws TURRETFX01 as a solid mesh"
                );
                checked += 1;
            }
        }
        assert!(checked >= 4, "only {checked} NVT80 states");
    }

    /// Two stock flashes the port never showed: the Ranger's (its skin's
    /// MUZZLEFX01 sub-object, on the skeleton's MUZZLE01; no bone is called
    /// MuzzleFX) and the Marauder's (BarrelFX01, which its states also
    /// HideSubObject). Every state naming either must resolve the flash
    /// to a bone the draw can show.
    #[test]
    #[cfg_attr(debug_assertions, ignore = "loads the installation")]
    fn stock_ranger_and_marauder_flashes_resolve_to_a_shown_flash() {
        let Ok(paths) = oxide_hour_tools::headless::InstallPaths::from_env() else {
            eprintln!("skipped: set OXIDE_HOUR_INSTALL");
            return;
        };
        if oxide_hour_core::env::var_os("OXIDE_HOUR_MOD_DIR").is_some_and(|v| !v.is_empty()) {
            eprintln!("skipped: stock only");
            return;
        }
        let mut fs = paths.open_file_system().expect("the game");
        let data = oxide_hour_tools::headless::load_game_data(&mut fs).expect("game data");
        let mut library = ModelLibrary::new();
        for template in [&b"AmericaInfantryRanger"[..], b"GLATankMarauder"] {
            let t = data.things.find_index(template).expect("a stock template");
            let mut checked = 0;
            for module in 0..library.module_count(&data.things, t) {
                let Some(d) = library.module_data(t, module).cloned() else {
                    continue;
                };
                for (i, s) in d.condition_states.iter().enumerate() {
                    if s.weapon_muzzle_flash.iter().all(Vec::is_empty) {
                        continue;
                    }
                    let state = crate::models::StateRef::State(i);
                    let crate::models::Shown::Model(model) =
                        library.state_model(&mut fs, &data.things, t, module, state)
                    else {
                        continue;
                    };
                    let info = library.state_info(t, module, state).expect("the state");
                    let misses = flash_misses(&library, model, info);
                    assert!(
                        misses.is_empty(),
                        "{} state {i}: {misses:?}",
                        String::from_utf8_lossy(template)
                    );
                    checked += 1;
                }
            }
            assert!(checked > 0, "{}", String::from_utf8_lossy(template));
        }
    }
}
