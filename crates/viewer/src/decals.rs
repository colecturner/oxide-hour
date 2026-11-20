//! What the client lays on the terrain: scorch marks
//! (`BaseHeightMapRenderObjClass::addScorch` / `updateScorches`), vehicle
//! tracks (`TerrainTracksRenderObjClass`) and the standing water's surface
//! (`WaterRenderObjClass::drawTrapezoidWater` with the soft shoreline of
//! `renderShoreLines`' destination alpha).

use crate::render3d::{Decal, DecalBlend, DecalVertex};
use iron_dunes_map::height_map::{TerrainLighting, WorldHeightMap, MAP_HEIGHT_SCALE};
use iron_dunes_viewer::MAP_XY_FACTOR;

/// `MAX_SCORCH_MARKS`, `MAX_SCORCH_VERTEX`, `MAX_SCORCH_INDEX`: the
/// community build's `W3DScorch` buffers (the screenshot oracle), not EA's
/// 8194 vertices, which hold under 200 marks of radius 15 and so
/// leave the older marks of a long battle undrawn while `addScorch` still
/// keeps them (s2 salvage-vs-special at frame 15000: 124 of its 317).
const MAX_SCORCH_MARKS: usize = 500;
const MAX_SCORCH_VERTEX: usize = 32768;
const MAX_SCORCH_INDEX: usize = 65535;
/// `SCORCH_MARKS_IN_TEXTURE`, `SCORCH_PER_ROW`.
const SCORCH_MARKS_IN_TEXTURE: i32 = 9;
const SCORCH_PER_ROW: i32 = 3;
/// `ScorchTextureClass`'s texture.
pub const SCORCH_TEXTURE: &[u8] = b"EXScorch01.tga";

/// One `TScorch`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scorch {
    pub location: [f32; 3],
    pub radius: f32,
    pub kind: i32,
}

/// The terrain's scorch marks, oldest first.
#[derive(Debug, Default, Clone)]
pub struct Scorches {
    pub marks: Vec<Scorch>,
}

impl Scorches {
    /// `addScorch`: the oldest goes when full; a near duplicate is dropped.
    pub fn add(&mut self, location: [f32; 3], radius: f32, kind: i32) {
        if self.marks.len() >= MAX_SCORCH_MARKS {
            self.marks.remove(0);
        }
        let limit = radius / 4.0;
        if self.marks.iter().any(|s| {
            (location[0] - s.location[0]).abs() < limit
                && (location[1] - s.location[1]).abs() < limit
                && (radius - s.radius).abs() < limit
                && s.kind == kind
        }) {
            return;
        }
        self.marks.push(Scorch {
            location,
            radius,
            kind,
        });
    }
}

/// The first terrain light's ambient plus half its diffuse, as the scorch
/// and track buffers shade their vertices: each times 255 truncated
/// (`REAL_TO_INT`) and packed unclamped as `B | G << 8 | R << 16`, so a
/// channel past 255 carries into the next one's bits.
pub fn terrain_shade(map: &WorldHeightMap) -> [f32; 3] {
    let Some(l) = map.lighting.as_ref() else {
        return [1.0; 3];
    };
    let t = &l.terrain_lighting[time_index(l.time_of_day)][0];
    let byte = |i: usize| ((t.ambient[i] + t.diffuse[i] / 2.0) * 255.0) as i32;
    let packed = byte(2) | (byte(1) << 8) | (byte(0) << 16);
    [16, 8, 0].map(|shift| ((packed >> shift) & 0xFF) as f32 / 255.0)
}

/// The colour the scorch buffer shades its vertices with, from the first
/// terrain light. EA's `BaseHeightMapRenderObjClass::updateScorches` takes
/// ambient plus half the diffuse per channel, times 255, and packs it
/// unclamped (`REAL_TO_INT(shadeB) | REAL_TO_INT(shadeG) << 8 | ...`), so
/// on a map whose light passes 255 a channel carries into its neighbour's
/// bits and the scorches turn blue (ShockWave's Homeland Alliance: brown
/// light packs to `[57, 40, 232]`). The port deviates on purpose and
/// follows the community build's `W3DScorch::updateScorches` (the
/// screenshot oracle, or8 0x474ad0): `(ambient + diffuse) * 0.5`, each
/// channel clamped to [0, 1] before packing. A client-only fix of a
/// visible retail bug; the logic never reads it.
pub fn scorch_shade(map: &WorldHeightMap) -> [f32; 3] {
    let Some(l) = map.lighting.as_ref() else {
        return [1.0; 3];
    };
    let t = &l.terrain_lighting[time_index(l.time_of_day)][0];
    scorch_shade_of(t.ambient, t.diffuse)
}

/// [`scorch_shade`] of one light: each channel `(a + d) * 0.5` clamped to
/// [0, 1], then packed to a byte (truncated) and back.
fn scorch_shade_of(ambient: [f32; 3], diffuse: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| {
        let c = ((ambient[i] + diffuse[i]) * 0.5).clamp(0.0, 1.0);
        f32::from((c * 255.0) as u8) / 255.0
    })
}

fn time_index(time_of_day: i32) -> usize {
    usize::try_from(time_of_day - 1).unwrap_or(1).min(3)
}

/// `getClipHeight`: the height at a map index clamped into the map.
fn clip_height(map: &WorldHeightMap, x: i32, y: i32) -> f32 {
    let x = x.clamp(0, map.width - 1);
    let y = y.clamp(0, map.height - 1);
    f32::from(map.get_height(x, y)) * MAP_HEIGHT_SCALE
}

/// `updateScorches`: newest first, each a grid over the map's vertices
/// about its location, lifted a tenth of a height step, its uv the mark's
/// cell of the 3-by-3 texture (spaced by 1.5 cells of a 4-cell texture).
pub fn scorch_decal(
    scorches: &Scorches,
    map: &WorldHeightMap,
    shade: [f32; 3],
    texture: Option<u32>,
) -> Option<Decal> {
    if scorches.marks.is_empty() {
        return None;
    }
    let border = map.border_size;
    let colour = [shade[0], shade[1], shade[2], 1.0];
    let amt_to_float = MAP_HEIGHT_SCALE / 10.0;
    let mut vertices = Vec::new();
    let (mut vertex_count, mut index_count) = (0usize, 0usize);
    for s in scorches.marks.iter().rev() {
        let (radius, loc) = (s.radius, s.location);
        let kind = if (0..SCORCH_MARKS_IN_TEXTURE).contains(&s.kind) {
            s.kind
        } else {
            0
        };
        let min_x = (((loc[0] - radius) / MAP_XY_FACTOR).floor() as i32).max(-border);
        let min_y = (((loc[1] - radius) / MAP_XY_FACTOR).floor() as i32).max(-border);
        let max_x = (((loc[0] + radius) / MAP_XY_FACTOR).ceil() as i32 + 1).min(map.width - border);
        let max_y =
            (((loc[1] + radius) / MAP_XY_FACTOR).ceil() as i32 + 1).min(map.height - border);
        let u_offset = (kind % SCORCH_PER_ROW) as f32 * 1.5;
        let v_offset = (kind / SCORCH_PER_ROW) as f32 * 1.5;
        let corner = |i: i32, j: i32| {
            let (x, y) = (i as f32 * MAP_XY_FACTOR, j as f32 * MAP_XY_FACTOR);
            DecalVertex {
                pos: [
                    x,
                    y,
                    amt_to_float + clip_height(map, i + border, j + border),
                ],
                uv: [
                    (u_offset + 0.5 + (x - loc[0]) / (2.0 * radius)) / (SCORCH_PER_ROW + 1) as f32,
                    (v_offset + 0.5 + (y - loc[1]) / (2.0 * radius)) / (SCORCH_PER_ROW + 1) as f32,
                ],
                colour,
            }
        };
        // `writeScorchToBuffer`: a mark with no vertices is skipped, and
        // the first that does not fit whole ends the buffer.
        let (count_x, count_y) = (max_x - min_x, max_y - min_y);
        if count_x <= 0 || count_y <= 0 {
            continue;
        }
        let grid = (count_x * count_y) as usize;
        let indices = 6 * ((count_x - 1) * (count_y - 1)) as usize;
        if vertex_count + grid > MAX_SCORCH_VERTEX || index_count + indices > MAX_SCORCH_INDEX {
            break;
        }
        vertex_count += grid;
        index_count += indices;
        for j in min_y..max_y - 1 {
            for i in min_x..max_x - 1 {
                let (a, b, c, d) = (
                    corner(i, j),
                    corner(i + 1, j),
                    corner(i + 1, j + 1),
                    corner(i, j + 1),
                );
                if crate::terrain3d::cell_flip(map, i + border, j + border) {
                    vertices.extend_from_slice(&[b, d, a, b, c, d]);
                } else {
                    vertices.extend_from_slice(&[a, c, d, a, b, c]);
                }
            }
        }
    }
    Some(Decal {
        texture,
        blend: DecalBlend::Ground,
        top_mip: false,
        vertices,
    })
}

/// `MaxTankTrackEdges`, `MaxTankTrackOpaqueEdges` and
/// `MaxTankTrackFadeDelay` (ms) of the high `StaticGameLOD`, and
/// GameData's `MaxTerrainTracks`.
pub const MAX_TANK_TRACK_EDGES: usize = 100;
pub const MAX_TANK_TRACK_OPAQUE_EDGES: usize = 25;
pub const MAX_TANK_TRACK_FADE_DELAY: f32 = 60000.0;
pub const MAX_TERRAIN_TRACKS: usize = 100;
/// `BRIDGE_OFFSET_FACTOR`.
pub const BRIDGE_OFFSET_FACTOR: f32 = 0.25;
/// `DEFAULT_TRACK_SPACING` and `DEFAULT_TRACK_WIDTH`.
pub const DEFAULT_TRACK_SPACING: f32 = MAP_XY_FACTOR * 1.4;
pub const DEFAULT_TRACK_WIDTH: f32 = 4.0;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Edge {
    pos: [[f32; 3]; 2],
    uv: [[f32; 2]; 2],
    time: f32,
    alpha: f32,
}

/// One `TerrainTracksRenderObjClass`: a ring of edges across the track.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub texture: Option<u32>,
    width: f32,
    length: f32,
    edges: Vec<Edge>,
    bottom: usize,
    top: usize,
    count: usize,
    total: u32,
    have_anchor: bool,
    have_cap: bool,
    airborne: bool,
    last_anchor: [f32; 3],
    /// Still bound to its object; unbound, it goes once its edges fade.
    pub bound: bool,
}

/// Where the track meets the ground: its height and the ground's normal.
pub type Ground = ([f32; 3], [f32; 3]);

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

impl Track {
    /// `bindTrack` / `init`: `width` across, an edge each `length`.
    pub fn new(width: f32, length: f32, texture: Option<u32>) -> Self {
        Self {
            texture,
            width,
            length,
            edges: vec![Edge::default(); MAX_TANK_TRACK_EDGES],
            bottom: 0,
            top: 0,
            count: 0,
            total: 0,
            have_anchor: false,
            have_cap: false,
            airborne: false,
            last_anchor: [0.0; 3],
            bound: true,
        }
    }

    pub fn set_airborne(&mut self) {
        self.airborne = true;
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// How many edges were ever laid, and the newest one's opacity.
    pub fn newest(&self) -> (u32, f32) {
        let last = self.top.checked_sub(1).unwrap_or(MAX_TANK_TRACK_EDGES - 1);
        (self.total, self.edges[last].alpha)
    }

    /// The edge `addEdgeToTrack` and `addCapEdgeToTrack` both lay: across
    /// the direction from the last anchor, raised a fifth of a cell.
    fn push_edge(&mut self, ground: Ground, now: f32, alpha: f32) {
        let (pos, normal) = ground;
        if self.count >= MAX_TANK_TRACK_EDGES {
            self.bottom += 1;
            self.count -= 1;
            if self.bottom >= MAX_TANK_TRACK_EDGES {
                self.bottom = 0;
            }
        }
        if self.top >= MAX_TANK_TRACK_EDGES {
            self.top = 0;
        }
        let mut dir = [
            pos[0] - self.last_anchor[0],
            pos[1] - self.last_anchor[1],
            0.0,
        ];
        let l = dir[0].hypot(dir[1]);
        if l > 0.0 {
            dir = dir.map(|c| c / l);
        }
        let x = cross(dir, normal);
        let half = self.width * 0.5;
        let mut left = [0, 1, 2].map(|i| pos[i] - half * x[i]);
        let mut right = [0, 1, 2].map(|i| pos[i] + half * x[i]);
        left[2] += 0.2 * MAP_XY_FACTOR;
        right[2] += 0.2 * MAP_XY_FACTOR;
        let v = if self.total & 1 != 0 { 0.0 } else { 1.0 };
        self.edges[self.top] = Edge {
            pos: [left, right],
            uv: [[0.0, v], [1.0, v]],
            time: now,
            alpha,
        };
        self.last_anchor = pos;
        self.count += 1;
        self.total += 1;
        self.top += 1;
    }

    fn far_enough(&self, pos: [f32; 3]) -> bool {
        let d = [0, 1, 2].map(|i| pos[i] - self.last_anchor[i]);
        d[0] * d[0] + d[1] * d[1] + d[2] * d[2] >= self.length * self.length
    }

    /// `addEdgeToTrack`.
    pub fn add_edge(&mut self, ground: Ground, now: f32) {
        if !self.have_anchor {
            self.last_anchor = ground.0;
            self.have_anchor = true;
            self.airborne = true;
            self.have_cap = true;
            return;
        }
        self.have_cap = false;
        if !self.far_enough(ground.0) {
            return;
        }
        let alpha = if self.airborne || self.count <= 1 {
            0.0
        } else {
            1.0
        };
        self.airborne = false;
        self.push_edge(ground, now, alpha);
    }

    /// `addCapEdgeToTrack`: ends the track with a transparent edge.
    pub fn add_cap_edge(&mut self, ground: Ground, now: f32) {
        if self.have_cap {
            return;
        }
        if self.count == 1 {
            self.have_cap = true;
            self.have_anchor = false;
            return;
        }
        if !self.far_enough(ground.0) {
            let last = self.top.checked_sub(1).unwrap_or(MAX_TANK_TRACK_EDGES - 1);
            self.edges[last].alpha = 0.0;
            self.have_cap = true;
            self.have_anchor = false;
            return;
        }
        self.push_edge(ground, now, 0.0);
        self.have_cap = true;
        self.have_anchor = false;
    }

    /// `TerrainTracksRenderObjClassSystem::update`'s fade of each edge
    /// over the fade delay, dropping the bottom edge once one has gone.
    pub fn update(&mut self, now: f32) {
        let (mut i, mut index) = (0, self.bottom);
        while i < self.count {
            if index >= MAX_TANK_TRACK_EDGES {
                index = 0;
            }
            let e = &mut self.edges[index];
            let diff = (1.0 - (now - e.time) / MAX_TANK_TRACK_FADE_DELAY).max(0.0);
            if e.alpha > 0.0 {
                e.alpha = diff;
            }
            if diff == 0.0 {
                self.bottom += 1;
                self.count -= 1;
                if self.bottom >= MAX_TANK_TRACK_EDGES {
                    self.bottom = 0;
                }
            }
            i += 1;
            index += 1;
        }
    }

    /// `flush`'s strip of the track's edges: older edges past the opaque
    /// count fade out, each edge's own alpha on top.
    pub fn decal(&self, shade: [f32; 3]) -> Option<Decal> {
        if self.count < 2 {
            return None;
        }
        let faded = (MAX_TANK_TRACK_EDGES - MAX_TANK_TRACK_OPAQUE_EDGES) as f32;
        let mut corners = Vec::with_capacity(self.count);
        for i in 0..self.count {
            let e = &self.edges[(self.bottom + i) % MAX_TANK_TRACK_EDGES];
            let mut fade = 1.0;
            if self.count - 1 - i >= MAX_TANK_TRACK_OPAQUE_EDGES {
                fade = 1.0 - ((self.count - i) - MAX_TANK_TRACK_OPAQUE_EDGES) as f32 / faded;
            }
            fade *= e.alpha;
            // `REAL_TO_INT(distanceFade * 255)`, truncated, into the
            // diffuse's alpha.
            let a = ((fade * 255.0) as i32 & 0xFF) as f32 / 255.0;
            let colour = [shade[0], shade[1], shade[2], a];
            corners.push([0, 1].map(|s| DecalVertex {
                pos: e.pos[s],
                uv: e.uv[s],
                colour,
            }));
        }
        let mut vertices = Vec::with_capacity((self.count - 1) * 6);
        for w in corners.windows(2) {
            let ([l0, r0], [l1, r1]) = (w[0], w[1]);
            vertices.extend_from_slice(&[l0, r0, r1, l0, r1, l1]);
        }
        Some(Decal {
            texture: self.texture,
            blend: DecalBlend::Ground,
            top_mip: false,
            vertices,
        })
    }
}

/// `computeTrackSpacing`: the distance between the `TREADFX01` and
/// `TREADFX02` bones plus a track's width, else the default spacing.
pub fn track_spacing(left: Option<[f32; 3]>, right: Option<[f32; 3]>) -> f32 {
    match (left, right) {
        (Some(l), Some(r)) => {
            let d = [r[0] - l[0], r[1] - l[1], r[2] - l[2]];
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() + DEFAULT_TRACK_WIDTH
        }
        _ => DEFAULT_TRACK_SPACING,
    }
}

/// How the standing water looks: `StandingWaterTexture` and the
/// `WaterTransparency` depths.
#[derive(Debug, Clone, PartialEq)]
pub struct WaterLook {
    pub texture_name: Vec<u8>,
    pub transparent_depth: f32,
    pub min_opacity: f32,
    pub standing_colour: [f32; 3],
    pub additive: bool,
    /// Each time of day's `DiffuseColor`, packed as the client keeps it
    /// (alpha, red, green, blue from the high byte).
    pub diffuse: [u32; 5],
}

impl Default for WaterLook {
    fn default() -> Self {
        Self {
            texture_name: b"TWWater01.tga".to_vec(),
            transparent_depth: 3.0,
            min_opacity: 1.0,
            standing_colour: [1.0; 3],
            additive: false,
            diffuse: [0xffff_ffff; 5],
        }
    }
}

/// `drawTrapezoidWater`'s vertex colour: with the standing colour left
/// white, the terrain's ambient plus each light's diffuse by how much it
/// shines down, times the time of day's water diffuse (whose low byte,
/// blue, the original reads as red).
pub fn water_shade(look: &WaterLook, map: &WorldHeightMap) -> [f32; 3] {
    let s = look.standing_colour;
    if s != [1.0; 3] {
        if s == [0.0; 3] {
            return [1.0; 3];
        }
        return s;
    }
    let Some(l) = map.lighting.as_ref() else {
        return [1.0; 3];
    };
    let lights: &[TerrainLighting] = &l.terrain_lighting[time_index(l.time_of_day)];
    let mut shade = lights[0].ambient;
    for light in lights {
        let down = -light.light_pos[2];
        if down > 0.0 {
            for (c, d) in shade.iter_mut().zip(light.diffuse) {
                *c += down * d;
            }
        }
    }
    let tod = usize::try_from(l.time_of_day).unwrap_or(0).min(4);
    let d = look.diffuse[tod];
    let water = [d & 0xff, (d >> 8) & 0xff, (d >> 16) & 0xff].map(|c| c as f32 / 255.0);
    [0, 1, 2].map(|i| (shade[i] * water[i]).min(1.0))
}

/// The water triangles as textured, shaded decal corners: `u`, `v` the
/// position over 150 (the shader adds the ripple), and the alpha
/// `renderShoreLines`' texture coordinate into the destination alpha
/// table: the depth over the transparent depth times the minimum opacity,
/// unclamped, for the shader to clamp per pixel (see
/// [`water_alpha_limit`]); 1 without a transparent depth.
pub fn water_vertices(
    water: &[[f32; 3]],
    look: &WaterLook,
    shade: [f32; 3],
    ground: &dyn Fn(f32, f32) -> f32,
) -> Vec<DecalVertex> {
    let transparent = look.transparent_depth * look.min_opacity;
    water
        .iter()
        .map(|&p| {
            let alpha = if transparent > 0.0 {
                (p[2] - ground(p[0], p[1])) / transparent
            } else {
                1.0
            };
            DecalVertex {
                pos: p,
                uv: [p[0] / 150.0, p[1] / 150.0],
                colour: [shade[0], shade[1], shade[2], alpha],
            }
        })
        .collect()
}

/// `initDestAlphaLUT`'s ceiling: the table's alpha is its coordinate
/// clamped to [0, 1], held to the minimum opacity; without a transparent
/// depth there are no shorelines and the water is opaque.
pub fn water_alpha_limit(look: &WaterLook) -> f32 {
    if look.transparent_depth * look.min_opacity > 0.0 {
        look.min_opacity
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    /// ShockWave Homeland Alliance's first terrain light at its time of
    /// day: EA's unclamped packing makes it blue, the clamp keeps it the
    /// light's own warm brown.
    #[test]
    fn an_overflowing_light_shades_scorches_brown_not_blue() {
        let (ambient, diffuse) = (
            [0.7254902, 0.6901961, 0.5568628],
            [1.0, 0.9411765, 0.7058824],
        );
        let byte = |i: usize| ((ambient[i] + diffuse[i] / 2.0) * 255.0) as i32;
        let packed = byte(2) | (byte(1) << 8) | (byte(0) << 16);
        let ea = [16, 8, 0].map(|shift| (packed >> shift) & 0xFF);
        assert_eq!(ea, [57, 40, 232], "EA's packing overflows to blue");
        let c = super::scorch_shade_of(ambient, diffuse).map(|v| (v * 255.0).round() as i32);
        assert_eq!(c, [220, 208, 161]);
        assert!(
            c[0] > c[1] && c[1] > c[2],
            "brown: red over green over blue"
        );
        // A light past 1 in every channel saturates to white.
        assert_eq!(super::scorch_shade_of([1.0; 3], [1.5; 3]), [1.0; 3]);
    }

    use super::*;

    fn flat(p: [f32; 3]) -> Ground {
        (p, [0.0, 0.0, 1.0])
    }

    #[test]
    fn water_corners_carry_the_unclamped_shoreline_coordinate() {
        let look = WaterLook {
            transparent_depth: 10.0,
            min_opacity: 0.5,
            ..WaterLook::default()
        };
        let ground = |x: f32, _y: f32| x;
        // Depth 10 - x over 10 * 0.5: past the table at x = 0, below it
        // on the dry side at x = 20.
        let v = water_vertices(
            &[[0.0, 0.0, 10.0], [20.0, 0.0, 10.0]],
            &look,
            [1.0; 3],
            &ground,
        );
        assert_eq!(v[0].colour[3], 2.0);
        assert_eq!(v[1].colour[3], -2.0);
        assert_eq!(water_alpha_limit(&look), 0.5);
        let opaque = WaterLook {
            transparent_depth: 0.0,
            ..look
        };
        assert_eq!(water_alpha_limit(&opaque), 1.0);
    }

    #[test]
    fn a_track_lays_an_edge_each_length_and_fades_them() {
        let mut t = Track::new(10.0, 10.0, None);
        t.add_edge(flat([0.0; 3]), 0.0);
        assert!(t.is_empty(), "the first point is only the anchor");
        t.add_edge(flat([5.0, 0.0, 0.0]), 33.0);
        assert!(t.is_empty(), "too close to the anchor");
        for k in 1..=4 {
            let p = [10.0 * k as f32, 0.0, 0.0];
            t.add_edge(flat(p), 33.0 * k as f32);
        }
        assert_eq!(t.count, 4);
        // Restarting from the air, the first edge is clear; then opaque.
        assert_eq!(t.edges[0].alpha, 0.0);
        assert_eq!(t.edges[2].alpha, 1.0);
        // Across the direction of travel (+x): y from -5 to 5.
        assert_eq!(t.edges[2].pos[0][1], 5.0);
        assert_eq!(t.edges[2].pos[1][1], -5.0);
        assert_eq!(t.edges[2].pos[0][2], 2.0);
        let d = t.decal([1.0; 3]).expect("a strip");
        assert_eq!(d.vertices.len(), 3 * 6);
        t.update(33.0 * 3.0 + MAX_TANK_TRACK_FADE_DELAY);
        assert!(t.count < 4, "faded edges leave");
    }

    /// s2 salvage-vs-special at frame 15000 holds 317 marks: the community
    /// build's buffers draw them all, where EA's 8194 vertices held only
    /// the newest 124 (here, 227 of the 6-by-6 grids).
    #[test]
    fn three_hundred_marks_all_draw() {
        let map = WorldHeightMap {
            width: 400,
            height: 400,
            data: vec![0; 400 * 400],
            ..WorldHeightMap::default()
        };
        let mut s = Scorches::default();
        for i in 0..317 {
            let (x, y) = (
                (i % 20) as f32 * 150.0 + 55.0,
                (i / 20) as f32 * 150.0 + 55.0,
            );
            s.add([x, y, 0.0], 25.0, 3);
        }
        assert_eq!(s.marks.len(), 317);
        let d = scorch_decal(&s, &map, [1.0; 3], None).expect("drawn");
        // Each mark from 30 to 80 takes the vertices 3 to 8 (past its
        // ceiling by one): 5 by 5 cells of two triangles.
        assert_eq!(d.vertices.len(), 317 * 5 * 5 * 6);
    }

    #[test]
    fn a_duplicate_scorch_is_dropped_and_the_oldest_goes_when_full() {
        let mut s = Scorches::default();
        s.add([0.0; 3], 8.0, 1);
        s.add([1.0, 1.0, 0.0], 8.0, 1);
        assert_eq!(s.marks.len(), 1);
        s.add([1.0, 1.0, 0.0], 8.0, 2);
        assert_eq!(s.marks.len(), 2);
        for i in 0..MAX_SCORCH_MARKS {
            s.add([100.0 * i as f32, 50.0, 0.0], 8.0, 0);
        }
        assert_eq!(s.marks.len(), MAX_SCORCH_MARKS);
        assert_eq!(s.marks[0].kind, 0);
    }
}
