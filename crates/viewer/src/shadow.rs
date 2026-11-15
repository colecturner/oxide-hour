//! Volume shadows as `W3DVolumetricShadow` builds them (`SHADOW_VOLUME`).
//!
//! - Geometry (`W3DShadowGeometry::initFromHLOD`): each mesh of the top
//!   level of detail but skins, and alpha-tested or blended meshes
//!   without `W3D_MESH_FLAG_CAST_SHADOW`. Duplicate positions are welded,
//!   and each triangle knows up to three neighbours
//!   (`buildPolygonNeighbors`).
//! - Each frame (`Update`, `updateMeshVolume`): the sun is a point
//!   `SUN_DISTANCE_FROM_GROUND` away along the objects' first light
//!   (`W3DShadowManager::setTimeOfDay`). Its height is clamped by
//!   `ShadowSizeX` as a sun elevation angle and, for an immobile object,
//!   by `updateOptimalExtrusionPadding`'s cliff checks. The silhouette
//!   edges (`buildSilhouette`) are extruded away from the light
//!   (`constructVolume`), far enough that the mesh box's top corners
//!   reach the floor under the object (`floorZ`).
//! - Drawing (`renderShadows`, `renderStencilShadows`): the volumes count
//!   into the stencil where they pass the depth test. Their faces toward
//!   the camera increment it, then the faces away decrement it,
//!   saturating. Where it stays at least 1, the screen is multiplied by the
//!   shadow colour. This includes the casters' own far sides.
//!
//! The volumes are rebuilt every frame. Retail caches them until the mesh
//! turns or the light moves past `cosAngleToCare`. Its frustum culling
//! only skips work.

use crate::models::{ModelInstance, ModelLibrary, Rows};
use iron_dunes_formats::w3d_render::RenderMesh;
use iron_dunes_logic::object::NewObjectContext;
use iron_dunes_map::height_map::WorldHeightMap;

/// `W3D_MESH_FLAG_CAST_SHADOW`.
const W3D_MESH_FLAG_CAST_SHADOW: u32 = 0x0000_8000;
const SUN_DISTANCE_FROM_GROUND: f32 = 10000.0;
const MAP_XY_FACTOR: f32 = 10.0;
const MAP_HEIGHT_SCALE: f32 = MAP_XY_FACTOR / 16.0;
const SHADOW_EXTRUSION_BUFFER: f32 = 0.1;
const AIRBORNE_UNIT_GROUND_DELTA: f32 = 2.0;
const MAX_EXTRUSION_LENGTH: f32 = 512.0 * MAP_XY_FACTOR;
const MAX_SHADOW_EXTRUSION_UNDER_OBJECT_BEFORE_CLAMP: f32 = 5.0;
const SHADOW_SAMPLING_INTERVAL: f32 = MAP_XY_FACTOR * 2.0;
const OVERHANGING_OBJECT_CLAMP_ANGLE: f32 = 80.0 / 180.0 * std::f32::consts::PI;

/// A triangle's neighbours, each with the shared edge's two vertices.
type Neighbours = [Option<(u32, [u32; 2])>; 3];

/// One mesh's shadow geometry (`W3DShadowGeometryMesh`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShadowMesh {
    /// The mesh's sub-object bone.
    bone: usize,
    /// The mesh's vertices; triangles index the first of each position.
    vertices: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
    normals: Vec<[f32; 3]>,
    /// Each triangle's neighbours with the shared edge's two vertices.
    neighbors: Vec<Neighbours>,
    /// The header box (`Get_Bounding_Box` in object space).
    min: [f32; 3],
    max: [f32; 3],
}

impl ShadowMesh {
    /// `W3DShadowGeometry::initFromHLOD` for one mesh on `bone`, or `None`
    /// when it casts no volume.
    pub fn new(mesh: &RenderMesh, bone: usize) -> Option<Self> {
        if mesh.is_skin() || mesh.triangles.is_empty() {
            return None;
        }
        // `Is_Alpha() || Is_Translucent()`: pass 0 alpha-tested or blended.
        let pass = mesh.passes.first();
        let shader_of = |t: usize| {
            let id = pass.map_or(Some(0), |p| p.shader_for(t).or(Some(0)));
            id.and_then(|i| mesh.shaders.get(i as usize))
        };
        let see_through = (0..mesh.triangles.len()).any(|t| {
            shader_of(t).is_some_and(|s| s.alpha_test != 0 || s.dest_blend != 0 || s.src_blend != 1)
        });
        if see_through && mesh.attributes & W3D_MESH_FLAG_CAST_SHADOW == 0 {
            return None;
        }
        let vertices = mesh.vertices.clone();
        if mesh
            .triangles
            .iter()
            .any(|t| t.iter().any(|&i| i as usize >= vertices.len()))
        {
            return None;
        }
        // Duplicate positions to their first instance.
        let mut first = std::collections::HashMap::new();
        let parent: Vec<u32> = vertices
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let key = v.map(|c| if c == 0.0 { 0 } else { c.to_bits() });
                *first.entry(key).or_insert(i as u32)
            })
            .collect();
        let triangles: Vec<[u32; 3]> = mesh
            .triangles
            .iter()
            .map(|t| t.map(|i| parent[i as usize]))
            .collect();
        let normals = triangles
            .iter()
            .map(|t| {
                let [v0, v1, v2] = t.map(|i| vertices[i as usize]);
                unit(cross(sub(v1, v2), sub(v1, v0)))
            })
            .collect::<Vec<_>>();
        let neighbors = neighbours(&triangles, &normals, vertices.len());
        Some(Self {
            bone,
            vertices,
            triangles,
            normals,
            neighbors,
            min: mesh.min,
            max: mesh.max,
        })
    }

    /// `buildSilhouette`: each edge between a triangle facing the light
    /// and one facing away, and a lit triangle's edges without
    /// neighbours, in the lit triangle's winding.
    fn silhouette(&self, light: [f32; 3], out: &mut Vec<[u32; 2]>) {
        let n = self.triangles.len();
        let visible: Vec<bool> = (0..n)
            .map(|i| {
                let v = self.vertices[self.triangles[i][0] as usize];
                dot(sub(v, light), self.normals[i]) < 0.0
            })
            .collect();
        let mut processed = vec![false; n];
        for i in 0..n {
            let mut neighbourless = false;
            for slot in self.neighbors[i] {
                let other = slot.map(|(j, _)| j as usize);
                if other.is_some_and(|j| processed[j]) {
                    continue;
                }
                if visible[i] {
                    match other {
                        None => neighbourless = true,
                        Some(j) if !visible[j] => out.push(self.edge(i, j)),
                        _ => {}
                    }
                } else if let Some(j) = other.filter(|&j| visible[j]) {
                    out.push(self.edge(j, i));
                }
            }
            if neighbourless {
                // `addNeighborlessEdges`.
                let t = self.triangles[i];
                for k in 0..3 {
                    let (s, e) = (t[k], t[(k + 1) % 3]);
                    let shared = self.neighbors[i]
                        .iter()
                        .flatten()
                        .any(|(_, [a, b])| (*a == s && *b == e) || (*b == s && *a == e));
                    if !shared {
                        out.push([s, e]);
                    }
                }
            }
            processed[i] = true;
        }
    }

    /// `addSilhouetteEdge`: the edge `visible` shares with `hidden`, in
    /// `visible`'s order. A neighbour it does not list takes its first
    /// slot's edge.
    fn edge(&self, visible: usize, hidden: usize) -> [u32; 2] {
        let slots = &self.neighbors[visible];
        let slot = slots
            .iter()
            .position(|s| s.is_some_and(|(j, _)| j as usize == hidden))
            .unwrap_or(0);
        let [a, b] = slots[slot].map_or([u32::MAX; 2], |(_, e)| e);
        let t = self.triangles[visible];
        if t[0] != a && t[0] != b {
            [t[1], t[2]]
        } else if t[1] != a && t[1] != b {
            [t[2], t[0]]
        } else {
            [t[0], t[1]]
        }
    }
}

/// `buildPolygonNeighbors`: for each triangle, each other one in turn
/// sharing two vertices, as an edge running the other way, whose normal
/// is not exactly opposite; three at most.
fn neighbours(
    triangles: &[[u32; 3]],
    normals: &[[f32; 3]],
    vertex_count: usize,
) -> Vec<Neighbours> {
    let mut by_vertex: Vec<Vec<u32>> = vec![Vec::new(); vertex_count];
    for (i, t) in triangles.iter().enumerate() {
        for &v in t {
            if by_vertex[v as usize].last() != Some(&(i as u32)) {
                by_vertex[v as usize].push(i as u32);
            }
        }
    }
    // The sign bit, flipped for a step of two: equal for edges running
    // the same way round both triangles.
    let way = |d: i32| (d < 0) ^ (d.abs() & 2 != 0);
    let mut out = vec![[None; 3]; triangles.len()];
    let mut candidates = Vec::new();
    for (i, poly) in triangles.iter().enumerate() {
        candidates.clear();
        for &v in poly {
            candidates.extend(by_vertex[v as usize].iter().copied());
        }
        candidates.sort_unstable();
        candidates.dedup();
        for &j in &candidates {
            let j = j as usize;
            if i == j {
                continue;
            }
            let other = &triangles[j];
            let (mut index1, mut index2) = (-1i64, -1i64);
            let mut pos = (0i32, 0i32);
            for (a, &pa) in poly.iter().enumerate() {
                for (b, &ob) in other.iter().enumerate() {
                    if pa != ob {
                        continue;
                    }
                    if index1 == -1 {
                        index1 = i64::from(pa);
                        pos = (a as i32, b as i32);
                    } else if index2 == -1 {
                        if way(a as i32 - pos.0) != way(b as i32 - pos.1) {
                            if (dot(normals[j], normals[i]) + 1.0).abs() <= 0.01 {
                                continue;
                            }
                            index2 = i64::from(pa);
                        }
                    } else {
                        index1 = -1;
                        index2 = -1;
                    }
                }
            }
            if index1 != -1 && index2 != -1 {
                if let Some(slot) = out[i].iter_mut().find(|s| s.is_none()) {
                    *slot = Some((j as u32, [index1 as u32, index2 as u32]));
                }
            }
        }
    }
    out
}

/// `LightPosWorld[0]` after `setTimeOfDay`: the objects' first light
/// reversed, `SUN_DISTANCE_FROM_GROUND` out.
pub fn light_position(map: Option<&WorldHeightMap>) -> [f32; 3] {
    let toward = map
        .and_then(|m| m.lighting.as_ref())
        .map(|l| {
            let time = usize::try_from(l.time_of_day - 1).unwrap_or(1).min(3);
            l.terrain_objects_lighting[time][0].light_pos.map(|c| -c)
        })
        .unwrap_or([0.45, -0.35, 0.82]);
    unit(toward).map(|c| c * SUN_DISTANCE_FROM_GROUND)
}

/// A caster this frame: its model instance and the template's
/// `ShadowSizeX` (a sun elevation limit in degrees) and immobility.
pub struct Caster<'a> {
    pub instance: &'a ModelInstance,
    pub size_x: f32,
    pub immobile: bool,
}

/// Every caster's shadow volume triangles in world space.
pub fn volumes(
    ctx: &NewObjectContext<'_>,
    casters: &[Caster<'_>],
    library: &ModelLibrary,
    palette: &[Rows],
) -> Vec<[f32; 3]> {
    let map = ctx.terrain.map(|t| t.height_map);
    let light = light_position(map);
    let ground = |x: f32, y: f32| ctx.terrain.map_or(0.0, |t| t.ground_height(x, y));
    let mut min_height = None;
    let mut out = Vec::new();
    let mut edges = Vec::new();
    for c in casters {
        let meshes = library.shadow(c.instance.model);
        if meshes.is_empty() {
            continue;
        }
        let base = c.instance.bone_base as usize;
        let Some(root) = palette.get(base) else {
            continue;
        };
        let pos = [root[0][3], root[1][3], root[2][3]];
        if pos == [0.0; 3] {
            continue;
        }
        // `setShadowLengthScale(tan(ShadowSizeX))`.
        let mut scale = if c.size_x != 0.0 {
            (c.size_x / 180.0 * std::f32::consts::PI).tan()
        } else {
            0.0
        };
        let zoffset = if (pos[2] - ground(pos[0], pos[1])).abs() >= AIRBORNE_UNIT_GROUND_DELTA {
            let min = *min_height.get_or_insert_with(|| map.map_or(0.0, lowest));
            (pos[2] - min).abs() + SHADOW_EXTRUSION_BUFFER
        } else if c.immobile {
            let (centre, extent) = library.bounds(c.instance.model);
            let (centre, extent) = world_box(root, centre, extent);
            remembered_padding(map, pos, centre, extent, light, &mut scale, &ground)
        } else {
            SHADOW_EXTRUSION_BUFFER
        };
        let floor = pos[2] - zoffset;
        let light = clamp_light(light, scale);
        for (m, mesh) in meshes.iter().enumerate() {
            let Some(rows) = palette.get(base + mesh.bone) else {
                continue;
            };
            let centre: [f32; 3] = std::array::from_fn(|i| (mesh.min[i] + mesh.max[i]) * 0.5);
            let extent: [f32; 3] = std::array::from_fn(|i| (mesh.max[i] - mesh.min[i]) * 0.5);
            let key = mesh_key(c.instance.model, m, rows, light, floor);
            let cached = MESH_VOLUMES.with(|v| {
                let mut v = v.borrow_mut();
                let pass = v.pass;
                v.volumes.get_mut(&key).map(|(used, tris)| {
                    *used = pass;
                    out.extend_from_slice(tris);
                })
            });
            if cached.is_some() {
                continue;
            }
            let first = out.len();
            let (centre, extent) = world_box(rows, centre, extent);
            // The longest extrusion any top corner needs to reach the floor.
            let mut scale_max = 0.0f32;
            for corner in top_corners(centre, extent) {
                let ray = sub(corner, light);
                let length = 1.0 / len(ray);
                let ray = ray.map(|c| c * length);
                let s = ((corner[2] - floor) / ray[2]).abs() * length;
                scale_max = scale_max.max(s);
            }
            let Some(inverse) = invert(rows) else {
                continue;
            };
            let light_object = apply(&inverse, light);
            edges.clear();
            mesh.silhouette(light_object, &mut edges);
            for &[s, e] in &edges {
                let at = |i: u32| mesh.vertices[i as usize];
                let extrude = |v: [f32; 3]| {
                    let d = sub(v, light_object);
                    [
                        v[0] + d[0] * scale_max,
                        v[1] + d[1] * scale_max,
                        v[2] + d[2] * scale_max,
                    ]
                };
                let (vs, ve) = (at(s), at(e));
                let (xs, xe) = (extrude(vs), extrude(ve));
                for v in [vs, xs, ve, ve, xs, xe] {
                    out.push(apply(rows, v));
                }
            }
            let tris = out[first..].to_vec();
            MESH_VOLUMES.with(|v| {
                let mut v = v.borrow_mut();
                let pass = v.pass;
                v.volumes.insert(key, (pass, tris));
            });
        }
    }
    MESH_VOLUMES.with(|v| {
        let mut v = v.borrow_mut();
        let pass = v.pass;
        // A mesh not drawn for a few frames has moved or gone.
        v.volumes.retain(|_, (used, _)| pass - *used < 4);
        v.pass += 1;
    });
    out
}

/// A mesh's volume, by its model and place in it, its world transform, the light and the
/// floor, which are all it is made of: a structure's stays the same from
/// frame to frame, as retail's cached volume does.
type MeshKey = ((u32, usize), [u32; 16]);

struct MeshVolumes {
    pass: u64,
    volumes: std::collections::HashMap<MeshKey, (u64, Vec<[f32; 3]>)>,
}

thread_local! {
    static MESH_VOLUMES: std::cell::RefCell<MeshVolumes> = std::cell::RefCell::new(MeshVolumes {
        pass: 0,
        volumes: std::collections::HashMap::new(),
    });
}

fn mesh_key(model: u32, mesh: usize, rows: &Rows, light: [f32; 3], floor: f32) -> MeshKey {
    let mut bits = [0u32; 16];
    for (i, v) in rows
        .iter()
        .flatten()
        .chain(&light)
        .chain(std::iter::once(&floor))
        .enumerate()
    {
        bits[i] = v.to_bits();
    }
    ((model, mesh), bits)
}

/// The [`optimal_padding`] answers of the map's immobile casters, which
/// retail works out once for each (`updateOptimalExtrusionPadding` runs
/// while the object has not moved). The answer depends only on its inputs
/// and the terrain, so it is kept by their bits and the map's.
type PaddingKey = (usize, [u32; 13]);

thread_local! {
    static PADDINGS: std::cell::RefCell<std::collections::HashMap<PaddingKey, (f32, f32)>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// [`optimal_padding`], remembered.
fn remembered_padding(
    map: Option<&WorldHeightMap>,
    pos: [f32; 3],
    centre: [f32; 3],
    extent: [f32; 3],
    light: [f32; 3],
    scale: &mut f32,
    ground: &dyn Fn(f32, f32) -> f32,
) -> f32 {
    let mut bits = [0u32; 13];
    for (i, v) in pos
        .iter()
        .chain(&centre)
        .chain(&extent)
        .chain(&light)
        .chain(std::iter::once(&*scale))
        .enumerate()
    {
        bits[i] = v.to_bits();
    }
    let key = (map.map_or(0, |m| std::ptr::from_ref(m) as usize), bits);
    if let Some((padding, new_scale)) = PADDINGS.with(|p| p.borrow().get(&key).copied()) {
        *scale = new_scale;
        return padding;
    }
    let padding = optimal_padding(pos, centre, extent, light, scale, ground);
    PADDINGS.with(|p| {
        let mut p = p.borrow_mut();
        if p.len() >= 16_384 {
            p.clear();
        }
        p.insert(key, (padding, *scale));
    });
    padding
}

/// `m_shadowLengthScale`'s limit: the light raised to at least that
/// elevation's tangent of its distance across.
fn clamp_light(mut light: [f32; 3], scale: f32) -> [f32; 3] {
    if scale != 0.0 {
        let new_z = (light[0] * light[0] + light[1] * light[1]).sqrt() * scale;
        if new_z > light[2] {
            light[2] = new_z;
        }
    }
    light
}

/// `updateOptimalExtrusionPadding`: how far below the object its volume
/// must reach so each top corner's shadow lands, walking each corner's
/// shadow for terrain falling away. It may raise the light (`scale`) when
/// the ground drops off a cliff below.
fn optimal_padding(
    pos: [f32; 3],
    centre: [f32; 3],
    extent: [f32; 3],
    light: [f32; 3],
    scale: &mut f32,
    ground: &dyn Fn(f32, f32) -> f32,
) -> f32 {
    let light = clamp_light(light, *scale);
    let mut last_valid = pos;
    let mut base_ground = pos[2];
    for corner in top_corners(centre, extent) {
        let ray = unit(sub(corner, light));
        let Some(contact) = cast_ray(corner, ray, ground) else {
            continue;
        };
        let shadow = [contact[0] - corner[0], contact[1] - corner[1], 0.0];
        let length = len(shadow);
        let steps = (length / SHADOW_SAMPLING_INTERVAL).ceil() as i32;
        let step = 1.0 / steps as f32;
        let mut t = step;
        for j in 0..steps {
            let point = [corner[0] + shadow[0] * t, corner[1] + shadow[1] * t];
            let height = ground(point[0], point[1]);
            if height < pos[2] - MAX_SHADOW_EXTRUSION_UNDER_OBJECT_BEFORE_CLAMP {
                if j == 0 {
                    base_ground = height;
                    *scale = OVERHANGING_OBJECT_CLAMP_ANGLE.tan();
                    break;
                }
                let clamp = sub(corner, last_valid);
                let mut angle = (clamp[2] / len(clamp)).asin();
                if angle >= std::f32::consts::FRAC_PI_2 || angle <= 0.0 {
                    angle = OVERHANGING_OBJECT_CLAMP_ANGLE;
                }
                let tan = angle.tan();
                if tan > *scale {
                    *scale = tan;
                }
                break;
            }
            if height < base_ground {
                base_ground = height;
                last_valid = [point[0], point[1], base_ground];
            }
            t += step;
        }
    }
    pos[2] - base_ground + SHADOW_EXTRUSION_BUFFER
}

/// The terrain's `Cast_Ray` along `ray` from `start`, to
/// `MAX_EXTRUSION_LENGTH`: where it first goes under the ground, or
/// `None` when it starts under it or never does.
fn cast_ray(start: [f32; 3], ray: [f32; 3], ground: &dyn Fn(f32, f32) -> f32) -> Option<[f32; 3]> {
    let at = |t: f32| {
        [
            start[0] + ray[0] * t,
            start[1] + ray[1] * t,
            start[2] + ray[2] * t,
        ]
    };
    let below = |p: [f32; 3]| p[2] < ground(p[0], p[1]);
    if below(start) {
        return None;
    }
    let step = MAP_XY_FACTOR * 0.25;
    let mut t0 = 0.0;
    while t0 < MAX_EXTRUSION_LENGTH {
        let t1 = (t0 + step).min(MAX_EXTRUSION_LENGTH);
        if below(at(t1)) {
            let (mut lo, mut hi) = (t0, t1);
            for _ in 0..12 {
                let mid = (lo + hi) * 0.5;
                if below(at(mid)) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            return Some(at(hi));
        }
        t0 = t1;
    }
    None
}

/// `BaseHeightMapRenderObjClass::getMinHeight`.
fn lowest(map: &WorldHeightMap) -> f32 {
    f32::from(map.data.iter().copied().min().unwrap_or(0)) * MAP_HEIGHT_SCALE
}

/// The four top corners of a box, as `updateMeshVolume` takes them.
fn top_corners(centre: [f32; 3], extent: [f32; 3]) -> [[f32; 3]; 4] {
    let c0 = [
        centre[0] + extent[0],
        centre[1] + extent[1],
        centre[2] + extent[2],
    ];
    let c1 = [c0[0] - 2.0 * extent[0], c0[1], c0[2]];
    let c2 = [c1[0], c1[1] - 2.0 * extent[1], c1[2]];
    let c3 = [c2[0] + 2.0 * extent[0], c2[1], c2[2]];
    [c0, c1, c2, c3]
}

/// An object-space box moved by `rows` (`AABoxClass` transformed): its
/// centre moved, its extent through the rotation's absolute values.
fn world_box(rows: &Rows, centre: [f32; 3], extent: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let c = apply(rows, centre);
    let e = std::array::from_fn(|r| (0..3).map(|k| rows[r][k].abs() * extent[k]).sum());
    (c, e)
}

fn apply(rows: &Rows, p: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|r| rows[r][0] * p[0] + rows[r][1] * p[1] + rows[r][2] * p[2] + rows[r][3])
}

/// The inverse of an affine 3x4 transform.
fn invert(m: &Rows) -> Option<Rows> {
    let a = |r: usize, c: usize| m[r][c];
    let det = a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1))
        - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0))
        + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0));
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let mut r = [[0.0f32; 4]; 3];
    r[0][0] = (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) * inv;
    r[0][1] = (a(0, 2) * a(2, 1) - a(0, 1) * a(2, 2)) * inv;
    r[0][2] = (a(0, 1) * a(1, 2) - a(0, 2) * a(1, 1)) * inv;
    r[1][0] = (a(1, 2) * a(2, 0) - a(1, 0) * a(2, 2)) * inv;
    r[1][1] = (a(0, 0) * a(2, 2) - a(0, 2) * a(2, 0)) * inv;
    r[1][2] = (a(0, 2) * a(1, 0) - a(0, 0) * a(1, 2)) * inv;
    r[2][0] = (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0)) * inv;
    r[2][1] = (a(0, 1) * a(2, 0) - a(0, 0) * a(2, 1)) * inv;
    r[2][2] = (a(0, 0) * a(1, 1) - a(0, 1) * a(1, 0)) * inv;
    for row in &mut r {
        row[3] = -(row[0] * a(0, 3) + row[1] * a(1, 3) + row[2] * a(2, 3));
    }
    Some(r)
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn len(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}

fn unit(a: [f32; 3]) -> [f32; 3] {
    let l = len(a);
    if l > 0.0 {
        a.map(|c| c / l)
    } else {
        a
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit cube's twelve triangles, wound outward.
    fn cube() -> ShadowMesh {
        let v = |x: f32, y: f32, z: f32| [x, y, z];
        let vertices = vec![
            v(0.0, 0.0, 0.0),
            v(1.0, 0.0, 0.0),
            v(1.0, 1.0, 0.0),
            v(0.0, 1.0, 0.0),
            v(0.0, 0.0, 1.0),
            v(1.0, 0.0, 1.0),
            v(1.0, 1.0, 1.0),
            v(0.0, 1.0, 1.0),
        ];
        let quads = [
            [0, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ];
        let mut triangles = Vec::new();
        for q in quads {
            triangles.push([q[0], q[1], q[2]]);
            triangles.push([q[0], q[2], q[3]]);
        }
        let mesh = RenderMesh {
            vertices,
            triangles,
            min: [0.0; 3],
            max: [1.0; 3],
            ..RenderMesh::default()
        };
        ShadowMesh::new(&mesh, 0).expect("an opaque mesh")
    }

    #[test]
    fn a_closed_mesh_has_three_neighbours_each() {
        let m = cube();
        assert!(m.normals[2][2] > 0.99, "the top faces up");
        for n in &m.neighbors {
            assert!(n.iter().all(Option::is_some));
        }
    }

    #[test]
    fn a_cube_lit_from_above_has_the_top_square_as_silhouette() {
        let m = cube();
        let mut edges = Vec::new();
        m.silhouette([0.5, 0.5, 100.0], &mut edges);
        assert_eq!(edges.len(), 4);
        for [a, b] in edges {
            assert!(m.vertices[a as usize][2] == 1.0 && m.vertices[b as usize][2] == 1.0);
        }
    }

    #[test]
    fn duplicate_positions_are_welded() {
        let mesh = RenderMesh {
            vertices: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [-0.0, 0.0, 0.0]],
            triangles: vec![[3, 1, 2]],
            ..RenderMesh::default()
        };
        let m = ShadowMesh::new(&mesh, 0).expect("opaque");
        assert_eq!(m.triangles, vec![[0, 1, 2]]);
    }
}
