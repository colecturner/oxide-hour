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
use iron_dunes_data::module::{
    ModelConditionInfo, ModuleData, W3DModelDrawModuleData, W3DProjectileStreamDrawModuleData,
};
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{NewObjectContext, Object, ObjectList, OBJECT_STATUS_DESTROYED};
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

/// `validateWeaponBarrelInfo`'s bone for a barrel (from 1): the numbered
/// name, else the plain one.
fn barrel_bone(library: &ModelLibrary, model: u32, name: &[u8], barrel: usize) -> Option<usize> {
    let skeleton = library.skeleton(model);
    let mut numbered = name.to_vec();
    numbered.extend_from_slice(format!("{barrel:02}").as_bytes());
    skeleton.bone(&numbered).or_else(|| skeleton.bone(name))
}

/// The barrel (from 0) the weapon last fired: `privateFireWeapon` moves
/// to the next barrel once a barrel's `ShotsPerBarrel` are spent, so a
/// full count means the shot came from the one before.
pub fn fired_barrel(w: &iron_dunes_logic::weapon::Weapon, ctx: &NewObjectContext<'_>) -> usize {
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
            if let Some(bone) = barrel_bone(library, model, name, fired_barrel(w, ctx) + 1) {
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
        fs: &mut iron_dunes_formats::vfs::FileSystem,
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

fn ground(ctx: &NewObjectContext<'_>, x: f32, y: f32) -> f32 {
    ctx.terrain.map_or(0.0, |t| t.ground_height(x, y))
}

/// A decal shadow (`queueDecal`): the texture stretched over
/// `ShadowSizeX` by `ShadowSizeY` about the object, `u` along its x axis
/// flattened, `v` that turned a quarter clockwise, shifted by the offsets;
/// laid on the ground as a grid that follows it. Without a size, twice
/// the model's object-space box's extent (`Get_Obj_Space_Bounding_Box`).
fn decal_shadow(
    ctx: &NewObjectContext<'_>,
    o: &Object,
    rows: &Rows,
    texture: Option<u32>,
    extent: [f32; 3],
) -> Option<Decal> {
    let t = &ctx.things.templates[o.template];
    let blend = if t.shadow_type & SHADOW_ALPHA_DECAL != 0 {
        DecalBlend::Alpha
    } else if t.shadow_type & SHADOW_ADDITIVE_DECAL != 0 {
        DecalBlend::Additive
    } else {
        DecalBlend::Multiply
    };
    let dx = if t.shadow_size_x != 0.0 {
        t.shadow_size_x
    } else {
        extent[0] * 2.0
    };
    let dy = if t.shadow_size_y != 0.0 {
        t.shadow_size_y
    } else {
        extent[1] * 2.0
    };
    if dx <= 0.0 || dy <= 0.0 {
        return None;
    }
    let (ou, ov) = (t.shadow_offset_x / dx, t.shadow_offset_y / dy);
    let mut u = [rows[0][0], rows[1][0]];
    let l = u[0].hypot(u[1]);
    if l == 0.0 {
        u = [1.0, 0.0];
    } else {
        u = [u[0] / l, u[1] / l];
    }
    // `Rotate_Z(-1, 0)`: a quarter turn clockwise.
    let v = [u[1], -u[0]];
    let p = o.position;
    const N: usize = 4;
    let corner = |i: usize, j: usize| {
        let s = -(0.5 + ou) + i as f32 / N as f32;
        let r = -(0.5 + ov) + j as f32 / N as f32;
        let x = p[0] + u[0] * s * dx + v[0] * r * dy;
        let y = p[1] + u[1] * s * dx + v[1] * r * dy;
        DecalVertex {
            pos: [x, y, ground(ctx, x, y) + 0.5],
            uv: [s + ou + 0.5, r + ov + 0.5],
            colour: [1.0; 4],
        }
    };
    let mut vertices = Vec::with_capacity(N * N * 6);
    for i in 0..N {
        for j in 0..N {
            let (a, b, c, d) = (
                corner(i, j),
                corner(i + 1, j),
                corner(i + 1, j + 1),
                corner(i, j + 1),
            );
            vertices.extend_from_slice(&[a, b, c, a, c, d]);
        }
    }
    Some(Decal {
        texture,
        blend,
        vertices,
    })
}

/// Each drawn model's shadow (`W3DShadowManager::addShadow`): a decal per
/// object with a decal type, and a volume caster per model of one whose
/// type is exactly `SHADOW_VOLUME`. Any other type draws none here: the
/// projected texture shadows of `SHADOW_PROJECTION` are not ported.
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
        << iron_dunes_data::thing::KIND_OF_NAMES
            .iter()
            .position(|kind| *kind == "IMMOBILE")
            .expect("a KindOf name");
    for (m, &index) in models.iter().zip(owners) {
        let o = &list.objects[index];
        let t = &ctx.things.templates[o.template];
        if t.shadow_type & (SHADOW_DECAL | SHADOW_ALPHA_DECAL | SHADOW_ADDITIVE_DECAL) != 0 {
            if last != Some(index) {
                let rows = crate::effects::object_rows(list, index);
                let texture = textures.decals.get(&o.template).copied().flatten();
                if texture.is_some() {
                    let (_, extent) = library.bounds(m.model);
                    decals.extend(decal_shadow(ctx, o, &rows, texture, extent));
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
}
