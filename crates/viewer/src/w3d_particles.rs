//! W3D particle emitters: a draw module whose model names an emitter
//! prototype (`W3D_CHUNK_EMITTER`, as the fire hydrant's `EXHydrant`
//! spray) gets a `ParticleEmitterClass` with its `ParticleBufferClass`:
//!
//! - `Emit` each frame while the emitter is visible (`Update_On_Visibilty`
//!   stops it while its drawable is hidden, as under the shroud): the
//!   frame's milliseconds go into the remainder, and each whole emission
//!   interval (`1000 / EmissionRate`, truncated) taken from it makes a
//!   burst, stamped that far back in time, until `MaxEmissions` particles
//!   (when set) have been made.
//! - A particle starts at a random point of the creation volume, moving
//!   at the base velocity plus a random one plus the outward velocity
//!   (along its offset, or x without one), both turned by the emitter's
//!   transform; it moves under the constant acceleration and dies at the
//!   lifetime. The buffer keeps `BurstSize * EmissionRate * (Lifetime +
//!   1)` particles at most, dropping the oldest.
//! - Colour, opacity, size, spin and orientation run through their
//!   keyframes linearly (keys at or past the lifetime end the table; the
//!   last segment heads for the first such key), each particle offset by
//!   its random value.
//! - When the drawable stops showing the emitter, its particles live on.
//!
//! - The frame mode splits the texture into a grid of frames, each
//!   particle showing the cell its frame keys pick.
//!
//! The random tables are drawn per particle, the emitter's transform is
//! not interpolated over the frame (no velocity inheritance), and the line
//! render modes are not drawn.

use crate::models::{ModelLibrary, Rows, Shown};
use crate::particles::{Rng, Shader, Sprite};
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_formats::w3d_render::{EmitterDef, Keys, Randomizer};
use iron_dunes_logic::object::{NewObjectContext, ObjectId, ObjectList, OBJECT_STATUS_DESTROYED};
use std::collections::{HashMap, HashSet, VecDeque};

/// One particle as `NewParticleStruct` makes it, with its random offsets.
#[derive(Debug, Clone, Copy)]
struct Particle {
    stamp: u32,
    position: [f32; 3],
    /// World units a millisecond.
    velocity: [f32; 3],
    colour: [f32; 3],
    opacity: f32,
    size: f32,
    spin: f32,
    orientation: f32,
    frame: f32,
}

/// `ParticleBufferClass`'s particles of one emitter.
#[derive(Debug)]
struct Buffer {
    emitter: u32,
    texture: Option<u32>,
    particles: VecDeque<Particle>,
    max_num: usize,
}

/// `ParticleEmitterClass`.
#[derive(Debug)]
struct Emitter {
    buffer: Buffer,
    /// `EmitRate`, milliseconds an emission.
    emit_rate: u32,
    emit_remain: u32,
    /// `ParticlesLeft` (counting only when `MaxParticles` is positive).
    particles_left: i32,
    complete: bool,
    active: bool,
    /// Seen this frame.
    seen: bool,
}

/// The emitters of the drawn objects and the buffers left by those gone.
#[derive(Debug)]
pub struct W3dEmitters {
    live: HashMap<(ObjectId, usize), Emitter>,
    orphans: Vec<Buffer>,
    rng: Rng,
    /// `WW3D::Get_Sync_Time`, milliseconds.
    sync: u32,
}

/// `Vector3Randomizer::Get_Vector`.
fn random_vector(r: Randomizer, rng: &mut Rng) -> [f32; 3] {
    let mut unit = || rng.real(-1.0, 1.0);
    match r {
        Randomizer::SolidBox(e) => [unit() * e[0], unit() * e[1], unit() * e[2]],
        Randomizer::SolidSphere(radius) => loop {
            let v = [unit(), unit(), unit()];
            if v.iter().map(|c| c * c).sum::<f32>() <= 1.0 {
                break v.map(|c| c * radius);
            }
        },
        Randomizer::HollowSphere(radius) => loop {
            let v = [unit(), unit(), unit()];
            let l2: f32 = v.iter().map(|c| c * c).sum();
            if l2 > 0.0 && l2 <= 1.0 {
                let l = l2.sqrt();
                break v.map(|c| c / l * radius);
            }
        },
        Randomizer::SolidCylinder(radius, height) => loop {
            let (x, y) = (unit(), unit());
            if x * x + y * y <= 1.0 {
                break [x * radius, y * radius, unit() * height];
            }
        },
        Randomizer::None => [0.0; 3],
    }
}

fn rotate(rows: &Rows, v: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|i| rows[i][0] * v[0] + rows[i][1] * v[1] + rows[i][2] * v[2])
}

/// The rotation part of `rows`, its scale taken out.
fn rotation(rows: &Rows) -> Rows {
    let mut r = *rows;
    for c in 0..3 {
        let l = (0..3).map(|i| rows[i][c] * rows[i][c]).sum::<f32>().sqrt();
        if l > 0.0 {
            for row in &mut r {
                row[c] /= l;
            }
        }
    }
    r
}

/// The keyframe table `Reset_Colors` and its kind build: times in
/// milliseconds from 0, values, and each segment's delta a millisecond
/// (zero after the last key when every key is before the lifetime).
fn table<T: Copy>(
    keys: &Keys<T>,
    max_age: u32,
    sub: impl Fn(T, T) -> T,
    scale: impl Fn(T, f32) -> T,
    zero: T,
) -> Vec<(u32, T, T)> {
    let mut out = vec![(0u32, keys.start, zero)];
    let mut next = None;
    for &(t, v) in &keys.keys {
        let ms = (t * 1000.0) as u32;
        if ms >= max_age {
            next = Some((t * 1000.0, v));
            break;
        }
        out.push((ms, v, zero));
    }
    for i in 0..out.len() - 1 {
        let dt = (out[i + 1].0 - out[i].0) as f32;
        out[i].2 = scale(sub(out[i + 1].1, out[i].1), 1.0 / dt);
    }
    if let Some((t, v)) = next {
        let last = out.len() - 1;
        let dt = t - out[last].0 as f32;
        out[last].2 = scale(sub(v, out[last].1), 1.0 / dt);
    }
    out
}

fn value<T: Copy>(table: &[(u32, T, T)], age: u32, add: impl Fn(T, T, f32) -> T) -> T {
    let k = table.iter().rposition(|k| age >= k.0).unwrap_or(0);
    let (t, v, d) = table[k];
    add(v, d, (age - t) as f32)
}

fn scalar_table(keys: &Keys<f32>, max_age: u32) -> Vec<(u32, f32, f32)> {
    table(keys, max_age, |a, b| a - b, |a, s| a * s, 0.0)
}

fn scalar(table: &[(u32, f32, f32)], age: u32) -> f32 {
    value(table, age, |v, d, dt| v + d * dt)
}

/// `Reset_Rotations`: orientation (rotations) at an age, integrating the
/// spin keys (rotations a second) linearly between them.
fn orientation(keys: &Keys<f32>, max_age: u32, age: u32) -> f32 {
    let per_ms = Keys {
        start: keys.start / 1000.0,
        keys: keys.keys.iter().map(|&(t, v)| (t, v / 1000.0)).collect(),
        random: 0.0,
    };
    let t = scalar_table(&per_ms, max_age);
    let mut total = 0.0;
    for (i, &(start, v, d)) in t.iter().enumerate() {
        let end = t.get(i + 1).map_or(age, |n| n.0.min(age));
        if age < start {
            break;
        }
        let dt = (end - start) as f32;
        total += (v + d * 0.5 * dt) * dt;
    }
    total
}

/// `PointGroupClass`'s texture frame grid: `1 << FrameRowColumnCountLog2`
/// cells a side (the emitter's frame mode, at most 16).
#[derive(Debug, Clone, Copy, PartialEq)]
struct FrameGrid {
    log2: u32,
}

impl FrameGrid {
    fn new(frame_mode: u32) -> Self {
        Self {
            log2: frame_mode.min(4),
        }
    }

    /// The cell of a particle's frame value: truncated to a byte
    /// (`(int)tmp_frame & 0xFF`), then masked to the grid's cells, read
    /// along each row from the top left.
    fn cell(self, frame: f32) -> [f32; 4] {
        let rows = 1u32 << self.log2;
        let mask = !(u32::MAX << (2 * self.log2));
        let f = ((frame as i32) & 0xff) as u32 & mask;
        let scale = 1.0 / rows as f32;
        let (u, v) = (f & (rows - 1), f >> self.log2);
        [u as f32 * scale, v as f32 * scale, scale, scale]
    }
}

/// The particle shader the emitter's W3D shader stands for.
fn shader_of(def: &EmitterDef) -> Shader {
    let s = def.shader;
    match (s.src_blend, s.dest_blend) {
        (1, 1) => Shader::Additive,
        (2, 5) => Shader::Alpha,
        (0, 2) => Shader::Multiply,
        _ => Shader::AlphaTest,
    }
}

impl W3dEmitters {
    pub fn new() -> Self {
        Self {
            live: HashMap::new(),
            orphans: Vec::new(),
            rng: Rng::new(0x5745_4d54),
            sync: 0,
        }
    }

    /// One frame: each drawn module showing an emitter emits (stopped
    /// while `obscured`), particles past their lifetime die, and the
    /// emitters of modules no longer showing one leave their particles.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
        animator: &crate::animate::Animator,
        obscured: &HashSet<u32>,
        frame_ms: u32,
    ) {
        self.sync = self.sync.wrapping_add(frame_ms);
        let sync = self.sync;
        for e in self.live.values_mut() {
            e.seen = false;
        }
        for &index in &list.registered {
            let o = &list.objects[index];
            if o.status & OBJECT_STATUS_DESTROYED != 0 || o.contained_by.is_some() {
                continue;
            }
            let Some(anim) = animator.object(o.id) else {
                continue;
            };
            for (module, m) in anim.modules.iter().enumerate() {
                let (Shown::Emitter(id), Some(state)) = (m.shown, m.state) else {
                    continue;
                };
                let key = (o.id, module);
                let texture = if self.live.get(&key).is_none_or(|e| e.buffer.emitter != id) {
                    let name = library.emitter(id).texture.clone();
                    library.texture(fs, &name)
                } else {
                    None
                };
                let def = library.emitter(id);
                if self.live.get(&key).is_some_and(|e| e.buffer.emitter != id) {
                    let old = self.live.remove(&key).expect("an emitter");
                    self.orphans.push(old.buffer);
                }
                let e = self.live.entry(key).or_insert_with(|| {
                    let rate = def.emission_rate;
                    let burst = def.burst_size.max(1);
                    let max_age = if def.lifetime > 0.0 {
                        def.lifetime
                    } else {
                        1.0
                    };
                    let mut max_num = (burst as f32 * rate * (max_age + 1.0)) as i32;
                    let max_particles = def.max_emissions as i32;
                    if max_particles > 0 {
                        max_num = max_num.min(max_particles);
                    }
                    Emitter {
                        buffer: Buffer {
                            emitter: id,
                            texture,
                            particles: VecDeque::new(),
                            max_num: max_num.max(2) as usize,
                        },
                        emit_rate: if rate > 0.0 {
                            (1000.0 / rate) as u32
                        } else {
                            1000
                        },
                        emit_remain: 0,
                        particles_left: max_particles,
                        complete: false,
                        active: false,
                        seen: true,
                    }
                });
                e.seen = true;
                // `Update_On_Visibilty`: `Start` when it shows, `Stop`
                // when it is hidden.
                let visible = !obscured.contains(&o.id);
                if visible && !e.active {
                    e.active = true;
                    if e.complete {
                        e.particles_left = def.max_emissions as i32;
                        e.complete = false;
                    }
                } else if !visible {
                    e.active = false;
                }
                if !e.active || e.complete {
                    continue;
                }
                let rows = crate::effects::model_root(list, ctx, library, index, module, state);
                emit(e, def, &rows, frame_ms, sync, &mut self.rng);
            }
        }
        let gone: Vec<_> = self
            .live
            .iter()
            .filter(|(_, e)| !e.seen)
            .map(|(k, _)| *k)
            .collect();
        for k in gone {
            let e = self.live.remove(&k).expect("an emitter");
            self.orphans.push(e.buffer);
        }
        // `Kill_Old_Particles`.
        let lifetime = |id: u32| {
            let d = library.emitter(id);
            (if d.lifetime > 0.0 { d.lifetime } else { 1.0 } * 1000.0) as u32
        };
        for b in self
            .live
            .values_mut()
            .map(|e| &mut e.buffer)
            .chain(self.orphans.iter_mut())
        {
            let max_age = lifetime(b.emitter);
            while b
                .particles
                .front()
                .is_some_and(|p| sync.wrapping_sub(p.stamp) >= max_age)
            {
                b.particles.pop_front();
            }
        }
        self.orphans.retain(|b| !b.particles.is_empty());
    }

    /// The particles as sprites.
    pub fn sprites(&self, library: &ModelLibrary, out: &mut Vec<Sprite>) {
        for b in self
            .live
            .values()
            .map(|e| &e.buffer)
            .chain(self.orphans.iter())
        {
            let def = library.emitter(b.emitter);
            if def.render_mode > 1 {
                continue;
            }
            let max_age = (if def.lifetime > 0.0 {
                def.lifetime
            } else {
                1.0
            } * 1000.0) as u32;
            let colours = table(
                &def.colors,
                max_age,
                |a, b| [0, 1, 2].map(|i| a[i] - b[i]),
                |a, s| a.map(|c| c * s),
                [0.0; 3],
            );
            let opacities = scalar_table(&def.opacities, max_age);
            let sizes = scalar_table(&def.sizes, max_age);
            let frames = scalar_table(&def.frames, max_age);
            let grid = FrameGrid::new(def.frame_mode);
            let shader = shader_of(def);
            let accel = def.acceleration.map(|a| a / 1_000_000.0);
            for p in &b.particles {
                let age = self.sync.wrapping_sub(p.stamp);
                let t = age as f32;
                let pos =
                    [0, 1, 2].map(|i| p.position[i] + (p.velocity[i] + 0.5 * accel[i] * t) * t);
                let c = value(&colours, age, |v, d, dt| {
                    [0, 1, 2].map(|i| v[i] + d[i] * dt)
                });
                let colour = [0, 1, 2].map(|i| (c[i] + p.colour[i]).clamp(0.0, 1.0));
                let alpha = (scalar(&opacities, age) + p.opacity).clamp(0.0, 1.0);
                let size = (scalar(&sizes, age) + p.size).max(0.0);
                if size <= 0.0 {
                    continue;
                }
                let turns = orientation(&def.rotations, max_age, age) + p.spin * t + p.orientation;
                // The orientation is kept as a byte of a turn.
                let byte = ((turns * 256.0) as i32 & 0xff) as f32;
                out.push(Sprite {
                    pos,
                    size,
                    colour: [colour[0], colour[1], colour[2], alpha],
                    angle: byte / 256.0 * std::f32::consts::TAU,
                    ground_aligned: false,
                    texture: b.texture,
                    shader,
                    uv: grid.cell(scalar(&frames, age) + p.frame),
                });
            }
        }
    }
}

impl Default for W3dEmitters {
    fn default() -> Self {
        Self::new()
    }
}

/// `ParticleEmitterClass::Create_New_Particles` for one frame.
fn emit(e: &mut Emitter, def: &EmitterDef, rows: &Rows, frame_ms: u32, sync: u32, rng: &mut Rng) {
    e.emit_remain += frame_ms;
    let burst = def.burst_size.max(1);
    let rot = rotation(rows);
    let origin = [rows[0][3], rows[1][3], rows[2][3]];
    let base = def.velocity.map(|v| v * 0.001);
    let outward = def.outward_velocity * 0.001;
    while e.emit_remain > e.emit_rate {
        e.emit_remain -= e.emit_rate;
        let stamp = sync.wrapping_sub(e.emit_remain);
        let mut n = burst;
        if e.particles_left > 0 {
            if n > e.particles_left as u32 {
                n = e.particles_left as u32;
                e.particles_left = 0;
            } else {
                e.particles_left -= n as i32;
            }
            if e.particles_left <= 0 {
                e.complete = true;
            }
        }
        for _ in 0..n {
            let offset = random_vector(def.creation_volume, rng);
            let mut velocity = random_vector(def.velocity_random, rng).map(|v| v * 0.001);
            if outward != 0.0 {
                let l2: f32 = offset.iter().map(|c| c * c).sum();
                let out = if l2 > 0.0 {
                    offset.map(|c| c * outward / l2.sqrt())
                } else {
                    [outward, 0.0, 0.0]
                };
                velocity = [0, 1, 2].map(|i| velocity[i] + out[i]);
            }
            velocity = [0, 1, 2].map(|i| velocity[i] + base[i]);
            let p = rotate(&rot, offset);
            let mut signed = |range: f32| rng.real(-1.0, 1.0) * range;
            let particle = Particle {
                stamp,
                position: [0, 1, 2].map(|i| p[i] + origin[i]),
                velocity: rotate(&rot, velocity),
                colour: def.colors.random.map(&mut signed),
                opacity: signed(def.opacities.random),
                size: signed(def.sizes.random),
                spin: signed(def.rotations.random) / 1000.0,
                orientation: signed(def.orientation_random),
                frame: signed(def.frames.random),
            };
            if e.buffer.particles.len() == e.buffer.max_num {
                e.buffer.particles.pop_front();
            }
            e.buffer.particles.push_back(particle);
        }
        if e.complete {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_at_or_past_the_lifetime_end_the_table_heading_for_that_key() {
        let keys = Keys {
            start: 1.5,
            keys: vec![(1.5, 1.0)],
            random: 0.0,
        };
        let t = scalar_table(&keys, 1500);
        assert_eq!(t.len(), 1);
        assert!((scalar(&t, 750) - 1.25).abs() < 1e-6);
        let keys = Keys {
            start: 0.0,
            keys: vec![(0.5, 1.0)],
            random: 0.0,
        };
        let t = scalar_table(&keys, 1500);
        assert_eq!(scalar(&t, 250), 0.5);
        assert_eq!(scalar(&t, 1000), 1.0);
    }

    #[test]
    fn a_frame_picks_its_grid_cell_along_the_rows() {
        let grid = FrameGrid::new(2);
        assert_eq!(grid.cell(0.0), [0.0, 0.0, 0.25, 0.25]);
        assert_eq!(grid.cell(5.9), [0.25, 0.25, 0.25, 0.25]);
        // 17 is past the 16 cells: the mask wraps it to 1.
        assert_eq!(grid.cell(17.0), [0.25, 0.0, 0.25, 0.25]);
        assert_eq!(FrameGrid::new(0).cell(3.0), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(FrameGrid::new(7).log2, 4);
    }

    #[test]
    fn whole_emission_intervals_make_bursts_stamped_back_in_time() {
        let def = EmitterDef {
            emission_rate: 40.0,
            burst_size: 2,
            lifetime: 1.0,
            max_emissions: 5.0,
            ..EmitterDef::default()
        };
        let mut e = Emitter {
            buffer: Buffer {
                emitter: 0,
                texture: None,
                particles: VecDeque::new(),
                max_num: 100,
            },
            emit_rate: 25,
            emit_remain: 0,
            particles_left: 5,
            complete: false,
            active: true,
            seen: true,
        };
        let rows = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        let mut rng = Rng::new(1);
        // 33 ms: one interval, 8 left over.
        emit(&mut e, &def, &rows, 33, 33, &mut rng);
        let stamps: Vec<u32> = e.buffer.particles.iter().map(|p| p.stamp).collect();
        assert_eq!(stamps, [25, 25]);
        // 41 ms: one more, 16 left over.
        emit(&mut e, &def, &rows, 33, 66, &mut rng);
        assert_eq!(e.buffer.particles.len(), 4);
        assert_eq!(e.buffer.particles[2].stamp, 50);
        // 49 ms: the burst is cut to the one particle left, which
        // completes the emitter.
        emit(&mut e, &def, &rows, 33, 99, &mut rng);
        let stamps: Vec<u32> = e.buffer.particles.iter().map(|p| p.stamp).collect();
        assert_eq!(stamps, [25, 25, 50, 50, 75]);
        assert!(e.complete);
    }
}
