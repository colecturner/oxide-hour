//! The shoreline waves (`W3DWaterTracks.cpp`'s `WaterTracksRenderSystem`):
//! the map's `.wak` file places wave fronts along its beaches, each a
//! textured quad that rolls in, stretches up the sand, slows, retreats
//! and fades, over and over.
//!
//! Retail advances every wave by a fixed 33 ms each time the water draws
//! (`WaterTracksRenderSystem::update`, "Lock framerate to 30 fps"); the
//! port advances them once per logic frame with the rest of the client,
//! which is the same at retail's 30 drawn frames a second and keeps them
//! from speeding up at a higher display rate.

use crate::render3d::{Decal, DecalBlend, DecalVertex};

/// `waveType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaveType {
    Pond,
    Ocean,
    CloseOcean,
    CloseOceanDouble,
    Radial,
    /// `WaveTypeStationary`: never in `waveTypeInfo`, nor written by the
    /// editor; kept for the drawing branch it has.
    Stationary,
}

impl WaveType {
    fn from_index(index: i32) -> Option<Self> {
        Some(match index {
            0 => Self::Pond,
            1 => Self::Ocean,
            2 => Self::CloseOcean,
            3 => Self::CloseOceanDouble,
            4 => Self::Radial,
            _ => return None,
        })
    }
}

/// `waveInfo`.
struct WaveInfo {
    final_width: f32,
    final_height: f32,
    wave_distance: f32,
    initial_velocity: f32,
    fade_ms: i32,
    initial_width_fraction: f32,
    initial_height_width_fraction: f32,
    time_to_compress: i32,
    second_wave_time_offset: i32,
}

/// `waveTypeInfo` (all of them draw `wave256.tga`).
const WAVE_TYPE_INFO: [WaveInfo; 5] = [
    // Pond
    WaveInfo {
        final_width: 28.0,
        final_height: 18.0,
        wave_distance: 25.0,
        initial_velocity: 0.018,
        fade_ms: 900,
        initial_width_fraction: 0.01,
        initial_height_width_fraction: 0.18,
        time_to_compress: 1500,
        second_wave_time_offset: 0,
    },
    // Ocean
    WaveInfo {
        final_width: 55.0,
        final_height: 36.0,
        wave_distance: 80.0,
        initial_velocity: 0.015,
        fade_ms: 2000,
        initial_width_fraction: 0.5,
        initial_height_width_fraction: 0.18,
        time_to_compress: 1000,
        second_wave_time_offset: 6267,
    },
    // Close Ocean
    WaveInfo {
        final_width: 55.0,
        final_height: 36.0,
        wave_distance: 80.0,
        initial_velocity: 0.015,
        fade_ms: 2000,
        initial_width_fraction: 0.05,
        initial_height_width_fraction: 0.18,
        time_to_compress: 1000,
        second_wave_time_offset: 6267,
    },
    // Close Ocean Double
    WaveInfo {
        final_width: 55.0,
        final_height: 36.0,
        wave_distance: 80.0,
        initial_velocity: 0.015,
        fade_ms: 4000,
        initial_width_fraction: 0.01,
        initial_height_width_fraction: 0.18,
        time_to_compress: 2000,
        second_wave_time_offset: 6267,
    },
    // Radial
    WaveInfo {
        final_width: 55.0,
        final_height: 27.0,
        wave_distance: 80.0,
        initial_velocity: 0.015,
        fade_ms: 2000,
        initial_width_fraction: 0.01,
        initial_height_width_fraction: 8.0,
        time_to_compress: 2000,
        second_wave_time_offset: 5367,
    },
];

/// The wave texture every type names.
pub const WAVE_TEXTURE: &[u8] = b"wave256.tga";

/// `update`'s fixed step: `Int timeDiff = 1.0f/30.0f*1000.0f`.
const STEP_MS: i32 = 33;

/// `Vector2::Rotate(theta)`.
fn rotate(v: [f32; 2], theta: f32) -> [f32; 2] {
    let (s, c) = (theta.sin(), theta.cos());
    [v[0] * c - v[1] * s, v[0] * s + v[1] * c]
}

fn add(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn scale(a: [f32; 2], s: f32) -> [f32; 2] {
    [a[0] * s, a[1] * s]
}

fn len2d(a: [f32; 2]) -> f32 {
    (a[0] * a[0] + a[1] * a[1]).sqrt()
}

/// One wave front (`WaterTracksObj`).
#[derive(Debug, Clone)]
pub struct Track {
    kind: WaveType,
    start_pos: [f32; 2],
    wave_dir: [f32; 2],
    perp_dir: [f32; 2],
    init_start: [f32; 2],
    init_end: [f32; 2],
    init_time_offset: i32,
    fade_ms: i32,
    total_ms: i32,
    elapsed_ms: i32,
    wave_initial_width: f32,
    wave_initial_height: f32,
    wave_final_width: f32,
    wave_final_height: f32,
    initial_velocity: f32,
    time_to_reach_beach: f32,
    front_slow_down_acc: f32,
    time_to_stop: f32,
    time_to_retreat: f32,
    back_slow_down_acc: f32,
    time_to_compress: f32,
    flip_u: bool,
}

impl Track {
    /// `WaterTracksObj::init(width, length, start, end, texture,
    /// waveTimeOffset)`, for a track already given its type.
    fn new(
        kind: WaveType,
        width: f32,
        length: f32,
        start: [f32; 2],
        end: [f32; 2],
        wave_time_offset: i32,
    ) -> Self {
        let info = &WAVE_TYPE_INFO[match kind {
            WaveType::Pond => 0,
            WaveType::Ocean => 1,
            WaveType::CloseOcean => 2,
            WaveType::CloseOceanDouble => 3,
            WaveType::Radial | WaveType::Stationary => 4,
        }];
        // Vector perpendicular to the wave's motion, then along it.
        let mut perp_dir = rotate(sub(end, start), -std::f32::consts::FRAC_PI_2);
        let l = len2d(perp_dir);
        if l > 0.0 {
            perp_dir = scale(perp_dir, 1.0 / l);
        }
        let mut wave_dir = rotate(perp_dir, std::f32::consts::FRAC_PI_2);
        let wave_distance = info.wave_distance;
        wave_dir = scale(wave_dir, wave_distance);
        // The start point moves out to sea by the distance the front
        // travels.
        let mut start_pos = sub(start, wave_dir);
        let initial_velocity = info.initial_velocity;
        let mut fade_ms = info.fade_ms;
        let wave_initial_width = length * info.initial_width_fraction;
        let wave_initial_height = wave_initial_width * info.initial_height_width_fraction;
        let wave_final_width = length;
        let wave_final_height = width;
        let time_to_reach_beach = (wave_distance - wave_final_height) / initial_velocity;
        let front_slow_down_acc =
            -(initial_velocity * initial_velocity) / (2.0 * wave_final_height);
        let time_to_stop = -initial_velocity / front_slow_down_acc;
        let mut time_to_retreat = (2.0 * wave_final_height / front_slow_down_acc).abs().sqrt();
        let mut total_ms = (time_to_reach_beach + time_to_stop + time_to_retreat) as i32;
        let back_slow_down_acc = 2.0 * wave_initial_height / (time_to_stop * time_to_stop);
        let time_to_compress = info.time_to_compress as f32;
        if kind == WaveType::Stationary {
            time_to_retreat = 1000.0;
            total_ms =
                (time_to_reach_beach + time_to_stop + fade_ms as f32 + time_to_retreat) as i32;
            start_pos = start;
            fade_ms = 1000;
        }
        Self {
            kind,
            start_pos,
            wave_dir,
            perp_dir,
            init_start: start,
            init_end: end,
            init_time_offset: wave_time_offset,
            fade_ms,
            total_ms,
            elapsed_ms: wave_time_offset,
            wave_initial_width,
            wave_initial_height,
            wave_final_width,
            wave_final_height,
            initial_velocity,
            time_to_reach_beach,
            front_slow_down_acc,
            time_to_stop,
            time_to_retreat,
            back_slow_down_acc,
            time_to_compress,
            flip_u: false,
        }
    }

    /// `update` then the part of `render` that changes the track: a wave
    /// past its cycle starts over.
    fn step(&mut self) {
        self.elapsed_ms += STEP_MS;
        let elapsed = self.elapsed_ms as f32;
        let restart = match self.kind {
            WaveType::Stationary => self.elapsed_ms >= self.total_ms,
            _ => elapsed >= self.time_to_reach_beach && self.elapsed_ms >= self.total_ms,
        };
        if restart {
            self.elapsed_ms = 0;
        }
    }

    /// `render`'s corners: the tail's left and right, then the front's,
    /// and the wave's alpha.
    fn corners(&self) -> ([[f32; 2]; 4], f32) {
        let oo_len = 1.0 / len2d(self.wave_dir);
        let along = scale(self.wave_dir, oo_len);
        let mut width_frac = 1.0f32;
        let elapsed = self.elapsed_ms as f32;
        let (tail, front, alpha);
        if self.kind == WaveType::Stationary {
            let f = sub(
                self.start_pos,
                scale(self.perp_dir, self.wave_final_width * 0.5),
            );
            front = f;
            tail = sub(f, scale(along, self.wave_final_height));
            let fade_from = self.time_to_reach_beach + self.time_to_stop - 1000.0;
            alpha = if elapsed > fade_from + self.fade_ms as f32 {
                (1.0 - (elapsed - (fade_from + self.fade_ms as f32)) / self.time_to_retreat)
                    .max(0.0)
            } else if elapsed > fade_from {
                ((elapsed - fade_from) / self.fade_ms as f32).min(1.0)
            } else {
                0.0
            };
        } else if elapsed < self.time_to_reach_beach {
            // Rolling in: only its speed places it, growing as it comes.
            let a = elapsed / self.time_to_reach_beach;
            width_frac = (self.wave_initial_width
                + a * (self.wave_final_width - self.wave_initial_width))
                / self.wave_final_width;
            let f = add(
                self.start_pos,
                scale(along, self.initial_velocity * elapsed),
            );
            let f = sub(
                f,
                scale(self.perp_dir, self.wave_final_width * 0.5 * width_frac),
            );
            front = f;
            tail = sub(f, scale(along, self.wave_initial_height));
            alpha = a;
        } else {
            // On the beach (a restart already happened in `step`):
            // slowing, then the back catching up and the whole retreating.
            let hit = add(
                self.start_pos,
                scale(along, self.initial_velocity * self.time_to_reach_beach),
            );
            let since = elapsed - self.time_to_reach_beach;
            let f = add(
                hit,
                scale(
                    along,
                    self.initial_velocity * since + 0.5 * self.front_slow_down_acc * since * since,
                ),
            );
            front = sub(f, scale(self.perp_dir, self.wave_final_width * 0.5));
            let backtrack = (elapsed - self.time_to_reach_beach - self.time_to_stop).max(0.0);
            alpha = 1.0 - (backtrack / self.fade_ms as f32).min(1.0);
            let mut t = sub(hit, scale(along, self.wave_initial_height));
            if elapsed > self.time_to_reach_beach + self.time_to_stop + self.time_to_compress {
                let c = self.time_to_stop + self.time_to_compress;
                t = add(t, scale(along, 0.5 * self.back_slow_down_acc * c * c));
                let newer = elapsed - (self.time_to_reach_beach + c);
                t = add(
                    t,
                    scale(along, 0.5 * self.front_slow_down_acc * newer * newer),
                );
            } else {
                t = add(
                    t,
                    scale(along, 0.5 * self.back_slow_down_acc * since * since),
                );
            }
            tail = sub(t, scale(self.perp_dir, self.wave_final_width * 0.5));
        }
        let across = scale(self.perp_dir, self.wave_final_width * width_frac);
        ([tail, add(tail, across), front, add(front, across)], alpha)
    }
}

/// `WaterTracksRenderSystem`: the bound tracks in its used list's order.
#[derive(Debug, Clone, Default)]
pub struct WaterTracks {
    tracks: Vec<Track>,
    texture: Option<u32>,
    /// `render`'s `waterHeight`, which keeps the last value found when a
    /// tail is not over water (uninitialized in retail, in practice the
    /// previous track's).
    last_water_z: f32,
}

/// `init`'s module count: no more tracks than this are bound.
const MODULES: usize = 2000;

impl WaterTracks {
    /// `loadTracks`: the records of a `.wak` file (start, end and type,
    /// the count last), each primary wave with a second following when
    /// its type has one.
    pub fn load(bytes: &[u8], texture: Option<u32>) -> Self {
        let mut tracks = Self {
            texture,
            ..Self::default()
        };
        if bytes.len() < 4 {
            return tracks;
        }
        let count = i32::from_le_bytes(bytes[bytes.len() - 4..].try_into().unwrap());
        let f = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let mut offset = 0usize;
        let mut flip_u = false;
        let mut i = 0;
        while i < count {
            // `tryagain`: a record already present is skipped, and counts.
            let record = loop {
                if offset + 20 > bytes.len() {
                    return tracks;
                }
                let at = offset;
                offset += 20;
                let start = [f(at), f(at + 4)];
                let end = [f(at + 8), f(at + 12)];
                let kind = i32::from_le_bytes(bytes[at + 16..at + 20].try_into().unwrap());
                if tracks.find(start, end, kind) {
                    i += 1;
                    continue;
                }
                break (start, end, kind);
            };
            let (start, end, kind) = record;
            if let Some(kind) = WaveType::from_index(kind) {
                let info = &WAVE_TYPE_INFO[kind as usize];
                flip_u = !flip_u;
                if tracks.bind(
                    Track::new(kind, info.final_height, info.final_width, start, end, 0),
                    flip_u,
                ) && info.second_wave_time_offset != 0
                {
                    tracks.bind(
                        Track::new(
                            kind,
                            info.final_height,
                            info.final_width,
                            start,
                            end,
                            info.second_wave_time_offset,
                        ),
                        !flip_u,
                    );
                }
            }
            i += 1;
        }
        tracks
    }

    /// `findTrack`.
    fn find(&self, start: [f32; 2], end: [f32; 2], kind: i32) -> bool {
        self.tracks
            .iter()
            .any(|t| t.init_start == start && t.init_end == end && t.kind as i32 == kind)
    }

    /// `bindTrack` then `init`: into the used list before the first track
    /// of its type, else at its head; every bound track then restarts at
    /// its offset (`SYNC_WAVES`).
    fn bind(&mut self, mut track: Track, flip_u: bool) -> bool {
        if self.tracks.len() >= MODULES {
            return false;
        }
        track.flip_u = flip_u;
        let at = self
            .tracks
            .iter()
            .position(|t| t.kind == track.kind)
            .unwrap_or(0);
        self.tracks.insert(at, track);
        for t in &mut self.tracks {
            t.elapsed_ms = t.init_time_offset;
        }
        true
    }

    /// One frame of the waves.
    pub fn step(&mut self) {
        for t in &mut self.tracks {
            t.step();
        }
    }

    /// `flush`'s quads, at the water's height under each tail plus 1.5,
    /// white with the wave's alpha (`PRELIT_DIFFUSE`, `_PresetAlphaShader`,
    /// two-sided), for `water_z`'s water heights (`isUnderwater`).
    pub fn draw(&mut self, water_z: impl Fn(f32, f32) -> Option<f32>) -> Option<Decal> {
        if self.tracks.is_empty() {
            return None;
        }
        let mut vertices = Vec::with_capacity(self.tracks.len() * 6);
        for t in &self.tracks {
            let (c, alpha) = t.corners();
            if let Some(z) = water_z(c[0][0], c[0][1]) {
                self.last_water_z = z;
            }
            let z = self.last_water_z + 1.5;
            // `REAL_TO_INT(waveAlpha*255.0f)` truncates.
            let a = (alpha * 255.0) as i32 as f32 / 255.0;
            let (u0, u1) = if t.flip_u { (1.0, 0.0) } else { (0.0, 1.0) };
            let corner = |p: [f32; 2], u: f32, v: f32| DecalVertex {
                pos: [p[0], p[1], z],
                uv: [u, v],
                colour: [1.0, 1.0, 1.0, a],
            };
            let v = [
                corner(c[0], u0, 0.0),
                corner(c[1], u1, 0.0),
                corner(c[2], u0, 1.0),
                corner(c[3], u1, 1.0),
            ];
            // The strip's indices 2, 0, 3, 1.
            vertices.extend_from_slice(&[v[2], v[0], v[3], v[0], v[3], v[1]]);
        }
        Some(Decal {
            texture: self.texture,
            blend: DecalBlend::Alpha,
            top_mip: false,
            vertices,
        })
    }
}

/// The `.wak` file beside a map: its name with the last four characters
/// replaced (`loadTracks`).
pub fn wak_path(map_path: &[u8]) -> Option<Vec<u8>> {
    let base = map_path.len().checked_sub(4)?;
    let mut path = map_path[..base].to_vec();
    path.extend_from_slice(b".wak");
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(start: [f32; 2], end: [f32; 2], kind: i32) -> Vec<u8> {
        let mut b = Vec::new();
        for v in [start[0], start[1], end[0], end[1]] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&kind.to_le_bytes());
        b
    }

    /// An ocean wave rolls in along start to end, slows on the sand and
    /// fades over its 12533 ms cycle; its second follows half a cycle
    /// behind; a repeated record is skipped, counts toward the total, and
    /// the record after it is read in its place.
    #[test]
    fn an_ocean_wave_cycles_with_its_second_half_a_cycle_behind() {
        let mut bytes = record([100.0, 100.0], [100.0, 101.0], 1);
        bytes.extend(record([100.0, 100.0], [100.0, 101.0], 1));
        bytes.extend(record([200.0, 100.0], [200.0, 101.0], 0));
        bytes.extend_from_slice(&2i32.to_le_bytes());
        let mut tracks = WaterTracks::load(&bytes, Some(7));
        // The pond (a new type) at the head, the second ocean wave before
        // the first.
        let kinds: Vec<_> = tracks.tracks.iter().map(|t| t.kind).collect();
        assert_eq!(kinds, [WaveType::Pond, WaveType::Ocean, WaveType::Ocean]);
        let (second, first) = (&tracks.tracks[1], &tracks.tracks[2]);
        assert_eq!((first.init_time_offset, second.init_time_offset), (0, 6267));
        assert!(first.flip_u && !second.flip_u);
        // (80 - 36) / 0.015 + 4800 + 4800.
        assert_eq!(first.total_ms, 12533);
        // It starts 80 units back from its start point.
        assert!(
            (first.start_pos[1] - 20.0).abs() < 1e-3,
            "{:?}",
            first.start_pos
        );
        let (c, a) = first.corners();
        assert_eq!(a, 0.0);
        assert!((c[2][1] - 20.0).abs() < 1e-3, "{c:?}");
        // Part way to the beach it is partly faded in, and nearer.
        for _ in 0..44 {
            tracks.step();
        }
        let (c, a) = tracks.tracks[2].corners();
        assert!((a - 1452.0 / 2933.333).abs() < 1e-3, "{a}");
        assert!((c[2][1] - (20.0 + 0.015 * 1452.0)).abs() < 1e-2, "{c:?}");
        // After a whole cycle it starts over.
        for _ in 44..380 {
            tracks.step();
        }
        assert_eq!(tracks.tracks[2].elapsed_ms, 0);
        let quads = tracks.draw(|_, _| Some(10.0)).unwrap();
        assert_eq!(quads.vertices.len(), 18);
        assert_eq!(quads.texture, Some(7));
        assert!(quads.vertices.iter().all(|v| v.pos[2] == 11.5));
    }

    #[test]
    fn the_wak_file_is_beside_the_map() {
        assert_eq!(
            wak_path(br"Maps\TournamentA\TournamentA.map").unwrap(),
            br"Maps\TournamentA\TournamentA.wak".to_vec()
        );
    }

    /// Tournament A's beach: 340 ocean records, each with its second
    /// wave, all drawn.
    #[test]
    fn tournament_a_has_its_beach_waves() {
        let Ok(paths) = oxide_hour_tools::headless::InstallPaths::from_env() else {
            eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
            return;
        };
        let mut fs = oxide_hour_formats::vfs::FileSystem::open(&paths.game, paths.base.as_deref())
            .expect("the game");
        let path = wak_path(br"Maps\TournamentA\TournamentA.map").unwrap();
        let mut bytes = Vec::new();
        assert!(matches!(fs.copy(&path, &mut bytes), Ok(Some(_))));
        let mut tracks = WaterTracks::load(&bytes, None);
        assert_eq!(tracks.tracks.len(), 680);
        assert!(tracks.tracks.iter().all(|t| t.kind == WaveType::Ocean));
        tracks.step();
        let quads = tracks.draw(|_, _| Some(0.0)).unwrap();
        assert_eq!(quads.vertices.len(), 680 * 6);
    }
}
