//! The client's particle systems (`ParticleSys.cpp`): templates from
//! `Data\INI\ParticleSystem.ini`, systems that emit bursts of particles from
//! their emission volume, and particles that move, grow, turn and fade
//! through their alpha and colour keyframes, one step a frame. Systems can
//! follow an object, a particle (`PerParticleAttachedSystem`) or feed a
//! slave system. The particle cap deletes the oldest particles of lower
//! priorities (`removeOldestParticles`) and the dynamic LOD's minimum
//! priority holds; wind motion, drawable particles, the heat haze of smudge
//! systems ([`is_smudge`]: not drawn, as on a card without it), the skip
//! mask and the ground-aligned AREA_EFFECT field cap are not ported;
//! streaks and volume particles are drawn as plain particles.

// The original works component by component; so does the port.
#![allow(clippy::needless_range_loop)]

use crate::models::{multiply, Rows, IDENTITY};
use oxide_hour_formats::ini::LineReader;
use std::collections::{BTreeMap, HashMap};

/// `W3DParticleSystemManager::doParticles`' "temporary hack": a system
/// whose `ParticleName` starts with `SMUD` (its first four bytes as a
/// `DWORD` against 0x44554D53, so case-sensitive) is a smudge, never drawn
/// as particles or a streak. Retail draws its particles as heat-haze
/// smudges (`W3DSmudgeManager`) on a card that supports them with heat
/// effects on, else not at all; the port draws no smudges.
pub fn is_smudge(texture: &[u8]) -> bool {
    texture.starts_with(b"SMUD")
}

/// `MAX_KEYFRAMES`.
pub const MAX_KEYFRAMES: usize = 8;
/// `MAX_SIZE_BONUS`.
const MAX_SIZE_BONUS: f32 = 50.0;

/// `GameClientRandomValueReal`'s generator: the viewer's own, as nothing
/// on the client side is checked against the original.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> u32 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) as u32
    }

    /// `GameClientRandomValueReal`: `hi` when the range is empty.
    pub fn real(&mut self, lo: f32, hi: f32) -> f32 {
        let delta = hi - lo;
        if delta <= 0.0 {
            return hi;
        }
        (self.next() as f32 / u32::MAX as f32) * delta + lo
    }

    /// `GameClientRandomValue`: an integer in `lo..=hi`.
    pub fn int(&mut self, lo: i32, hi: i32) -> i32 {
        if hi <= lo {
            return hi;
        }
        lo + (self.next() % (hi - lo + 1) as u32) as i32
    }
}

/// A uniform `GameClientRandomVariable`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Range {
    pub low: f32,
    pub high: f32,
}

impl Range {
    pub fn value(&self, rng: &mut Rng) -> f32 {
        rng.real(self.low, self.high)
    }
}

/// `ParticleShaderType`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Shader {
    #[default]
    Invalid,
    Additive,
    Alpha,
    AlphaTest,
    Multiply,
}

/// `ParticleType`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Invalid,
    Particle,
    Drawable,
    Streak,
    VolumeParticle,
    Smudge,
}

/// `EmissionVelocityType`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum VelocityType {
    #[default]
    Invalid,
    Ortho,
    Spherical,
    Hemispherical,
    Cylindrical,
    Outward,
}

/// `EmissionVolumeType`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum VolumeType {
    #[default]
    Invalid,
    Point,
    Line,
    Box,
    Sphere,
    Cylinder,
}

/// `ParticleSystemTemplate`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Template {
    pub name: Vec<u8>,
    pub priority: usize,
    pub shader: Shader,
    pub kind: Kind,
    /// `ParticleName`: the texture.
    pub texture: Vec<u8>,
    angle_z: Range,
    angular_rate_z: Range,
    angular_damping: Range,
    velocity_damping: Range,
    gravity: f32,
    slave: Vec<u8>,
    slave_offset: [f32; 3],
    attached: Vec<u8>,
    lifetime: Range,
    system_lifetime: u32,
    size: Range,
    start_size_rate: Range,
    size_rate: Range,
    size_rate_damping: Range,
    alpha: [(Range, u32); MAX_KEYFRAMES],
    colour: [([f32; 3], u32); MAX_KEYFRAMES],
    colour_scale: Range,
    burst_delay: Range,
    burst_count: Range,
    initial_delay: Range,
    drift: [f32; 3],
    velocity_type: VelocityType,
    /// `m_emissionVelocity`, a union: ortho x, y, z; spherical and
    /// hemispherical speed in 0; cylindrical radial and normal, and outward
    /// speed and other speed, in 0 and 1.
    velocity: [Range; 3],
    volume_type: VolumeType,
    /// `m_emissionVolume`, a union: line start and end; box half size in
    /// 0..3; sphere radius in 0; cylinder radius and length in 0 and 1.
    volume: [f32; 6],
    hollow: bool,
    ground_aligned: bool,
    emit_above_ground_only: bool,
    up_towards_emitter: bool,
    /// A system has been made of it.
    used: bool,
}

/// `PARTICLE_PRIORITY_LOWEST`, `WEAPON_EXPLOSION`'s index.
const PRIORITY_LOWEST: usize = 1;

const SHADER_NAMES: [&str; 5] = ["NONE", "ADDITIVE", "ALPHA", "ALPHA_TEST", "MULTIPLY"];
const KIND_NAMES: [&str; 6] = [
    "NONE",
    "PARTICLE",
    "DRAWABLE",
    "STREAK",
    "VOLUME_PARTICLE",
    "SMUDGE",
];
const VELOCITY_NAMES: [&str; 6] = [
    "NONE",
    "ORTHO",
    "SPHERICAL",
    "HEMISPHERICAL",
    "CYLINDRICAL",
    "OUTWARD",
];
const VOLUME_NAMES: [&str; 6] = ["NONE", "POINT", "LINE", "BOX", "SPHERE", "CYLINDER"];
const PRIORITY_NAMES: [&str; 14] = [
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

fn real(token: Option<&str>) -> f32 {
    token
        .and_then(|t| oxide_hour_formats::ini::scan_real(t.as_bytes()))
        .unwrap_or(0.0)
}

fn index(names: &[&str], token: Option<&str>) -> usize {
    token
        .and_then(|t| names.iter().position(|n| n.eq_ignore_ascii_case(t)))
        .unwrap_or(0)
}

fn boolean(token: Option<&str>) -> bool {
    token.is_some_and(|t| t.eq_ignore_ascii_case("yes") || t == "1")
}

/// `INI::parseCoord3D`: `X:1 Y:2 Z:3`.
fn coord(tokens: &[&str]) -> [f32; 3] {
    let mut out = [0.0; 3];
    for t in tokens {
        if let Some((axis, value)) = t.split_once(':') {
            let i = match axis.to_ascii_uppercase().as_str() {
                "X" => 0,
                "Y" => 1,
                "Z" => 2,
                _ => continue,
            };
            out[i] = real(Some(value));
        }
    }
    out
}

fn range(tokens: &[&str]) -> Range {
    Range {
        low: real(tokens.first().copied()),
        high: real(tokens.get(1).copied()),
    }
}

impl Template {
    fn set(&mut self, key: &str, tokens: &[&str]) {
        let first = tokens.first().copied();
        let keyframe = |prefix: &str| -> Option<usize> {
            let n: usize = key.strip_prefix(prefix)?.parse().ok()?;
            (1..=MAX_KEYFRAMES).contains(&n).then(|| n - 1)
        };
        if let Some(i) = keyframe("Alpha") {
            self.alpha[i] = (range(tokens), real(tokens.get(2).copied()) as u32);
            return;
        }
        if let Some(i) = keyframe("Color") {
            // `parseRGBColorKeyframe`: R:, G:, B: out of 255, then the frame.
            let mut c = [0.0; 3];
            for t in tokens {
                if let Some((channel, value)) = t.split_once(':') {
                    let i = match channel.to_ascii_uppercase().as_str() {
                        "R" => 0,
                        "G" => 1,
                        "B" => 2,
                        _ => continue,
                    };
                    c[i] = real(Some(value)) / 255.0;
                }
            }
            let frame = tokens
                .iter()
                .rev()
                .find(|t| !t.contains(':'))
                .map_or(0, |t| real(Some(t)) as u32);
            self.colour[i] = (c, frame);
            return;
        }
        match key {
            "Priority" => self.priority = index(&PRIORITY_NAMES, first),
            "Shader" => {
                self.shader = match index(&SHADER_NAMES, first) {
                    1 => Shader::Additive,
                    2 => Shader::Alpha,
                    3 => Shader::AlphaTest,
                    4 => Shader::Multiply,
                    _ => Shader::Invalid,
                }
            }
            "Type" => {
                self.kind = match index(&KIND_NAMES, first) {
                    1 => Kind::Particle,
                    2 => Kind::Drawable,
                    3 => Kind::Streak,
                    4 => Kind::VolumeParticle,
                    5 => Kind::Smudge,
                    _ => Kind::Invalid,
                }
            }
            "ParticleName" => self.texture = first.unwrap_or("").as_bytes().to_vec(),
            "AngleZ" => self.angle_z = range(tokens),
            "AngularRateZ" => self.angular_rate_z = range(tokens),
            "AngularDamping" => self.angular_damping = range(tokens),
            "VelocityDamping" => self.velocity_damping = range(tokens),
            "Gravity" => self.gravity = real(first),
            "SlaveSystem" => self.slave = first.unwrap_or("").as_bytes().to_vec(),
            "SlavePosOffset" => self.slave_offset = coord(tokens),
            "PerParticleAttachedSystem" => {
                self.attached = first.unwrap_or("").as_bytes().to_vec();
            }
            "Lifetime" => self.lifetime = range(tokens),
            "SystemLifetime" => self.system_lifetime = real(first) as u32,
            "Size" => self.size = range(tokens),
            "StartSizeRate" => self.start_size_rate = range(tokens),
            "SizeRate" => self.size_rate = range(tokens),
            "SizeRateDamping" => self.size_rate_damping = range(tokens),
            "ColorScale" => self.colour_scale = range(tokens),
            "BurstDelay" => self.burst_delay = range(tokens),
            "BurstCount" => self.burst_count = range(tokens),
            "InitialDelay" => self.initial_delay = range(tokens),
            "DriftVelocity" => self.drift = coord(tokens),
            "VelocityType" => {
                self.velocity_type = match index(&VELOCITY_NAMES, first) {
                    1 => VelocityType::Ortho,
                    2 => VelocityType::Spherical,
                    3 => VelocityType::Hemispherical,
                    4 => VelocityType::Cylindrical,
                    5 => VelocityType::Outward,
                    _ => VelocityType::Invalid,
                }
            }
            "VelOrthoX"
            | "VelSpherical"
            | "VelHemispherical"
            | "VelCylindricalRadial"
            | "VelOutward" => self.velocity[0] = range(tokens),
            "VelOrthoY" | "VelCylindricalNormal" | "VelOutwardOther" => {
                self.velocity[1] = range(tokens);
            }
            "VelOrthoZ" => self.velocity[2] = range(tokens),
            "VolumeType" => {
                self.volume_type = match index(&VOLUME_NAMES, first) {
                    1 => VolumeType::Point,
                    2 => VolumeType::Line,
                    3 => VolumeType::Box,
                    4 => VolumeType::Sphere,
                    5 => VolumeType::Cylinder,
                    _ => VolumeType::Invalid,
                }
            }
            "VolLineStart" | "VolBoxHalfSize" => {
                self.volume[..3].copy_from_slice(&coord(tokens));
            }
            "VolLineEnd" => self.volume[3..].copy_from_slice(&coord(tokens)),
            "VolSphereRadius" | "VolCylinderRadius" => self.volume[0] = real(first),
            "VolCylinderLength" => self.volume[1] = real(first),
            "IsHollow" => self.hollow = boolean(first),
            "IsGroundAligned" => self.ground_aligned = boolean(first),
            "IsEmitAboveGroundOnly" => self.emit_above_ground_only = boolean(first),
            "IsParticleUpTowardsEmitter" => self.up_towards_emitter = boolean(first),
            _ => {}
        }
    }
}

/// Every `ParticleSystem` block of an INI file, a later one of a name
/// replacing the earlier.
pub fn parse_templates(bytes: &[u8], out: &mut Vec<Template>) {
    let mut lines = LineReader::new(bytes);
    let mut current: Option<Template> = None;
    while !lines.is_end_of_file() {
        let line = String::from_utf8_lossy(lines.read_line()).into_owned();
        let mut words = line.split([' ', '=']).filter(|w| !w.is_empty());
        let Some(first) = words.next() else { continue };
        let rest: Vec<&str> = words.collect();
        match (&mut current, first) {
            (None, "ParticleSystem") => {
                // `ParticleSystemInfo::ParticleSystemInfo`: a template with
                // no `Priority` line is `PARTICLE_PRIORITY_LOWEST`
                // (`WEAPON_EXPLOSION`), not `NONE`, which the minimum
                // priority would never let make a particle (ShockWave's
                // TankStruckERASmoke and TankStruckERAparks).
                current = Some(Template {
                    name: rest.first().copied().unwrap_or("").as_bytes().to_vec(),
                    priority: PRIORITY_LOWEST,
                    ..Template::default()
                });
            }
            (Some(_), "End") => {
                let t = current.take().expect("a template");
                match out
                    .iter_mut()
                    .find(|o| o.name.eq_ignore_ascii_case(&t.name))
                {
                    Some(old) => *old = t,
                    None => out.push(t),
                }
            }
            (Some(t), key) => t.set(key, &rest),
            (None, _) => {}
        }
    }
}

/// A particle's template name, position, size and colour.
pub type PriorityParticle<'a> = (&'a [u8], [f32; 3], f32, [f32; 3]);

/// What `generateParticleInfo` hands a new particle.
#[derive(Debug, Clone, Copy, Default)]
struct ParticleInfo {
    pos: [f32; 3],
    vel: [f32; 3],
    vel_damping: f32,
    angular_damping: f32,
    angle_z: f32,
    angular_rate_z: f32,
    lifetime: u32,
    size: f32,
    size_rate: f32,
    size_rate_damping: f32,
    alpha: [(f32, u32); MAX_KEYFRAMES],
    colour: [([f32; 3], u32); MAX_KEYFRAMES],
    colour_scale: f32,
    emitter: [f32; 3],
}

/// `Particle`.
#[derive(Debug, Clone)]
struct Particle {
    pos: [f32; 3],
    vel: [f32; 3],
    accel: [f32; 3],
    angle_z: f32,
    angular_rate_z: f32,
    angular_damping: f32,
    vel_damping: f32,
    lifetime_left: u32,
    created: u32,
    size: f32,
    size_rate: f32,
    size_rate_damping: f32,
    alpha_keys: [(f32, u32); MAX_KEYFRAMES],
    alpha: f32,
    alpha_rate: f32,
    alpha_target: usize,
    colour_keys: [([f32; 3], u32); MAX_KEYFRAMES],
    colour: [f32; 3],
    colour_rate: [f32; 3],
    colour_target: usize,
    colour_scale: f32,
    emitter: [f32; 3],
    up_towards_emitter: bool,
    /// The system this particle carries (`m_systemUnderControl`).
    controls: Option<u32>,
    /// `m_personality`: its system's count of particles added before it
    /// (`ParticleSystem::addParticle`), which a streak's texture follows.
    personality: u32,
    /// Its place in the manager's creation order (`m_allParticlesHead`'s
    /// lists, which `removeOldestParticles` empties from the head).
    seq: u64,
}

impl Particle {
    fn new(info: &ParticleInfo, frame: u32, up_towards_emitter: bool) -> Self {
        let mut p = Self {
            pos: info.pos,
            vel: info.vel,
            accel: [0.0; 3],
            angle_z: info.angle_z,
            angular_rate_z: info.angular_rate_z,
            angular_damping: info.angular_damping,
            vel_damping: info.vel_damping,
            lifetime_left: info.lifetime,
            created: frame,
            size: info.size,
            size_rate: info.size_rate,
            size_rate_damping: info.size_rate_damping,
            alpha_keys: info.alpha,
            alpha: info.alpha[0].0,
            alpha_rate: 0.0,
            alpha_target: 1,
            colour_keys: info.colour,
            colour: info.colour[0].0,
            colour_rate: [0.0; 3],
            colour_target: 1,
            colour_scale: info.colour_scale,
            emitter: info.emitter,
            up_towards_emitter,
            controls: None,
            personality: 0,
            seq: 0,
        };
        p.compute_alpha_rate();
        p.compute_colour_rate();
        p
    }

    /// The key's frame, 0 past the last key.
    fn alpha_frame(&self, key: usize) -> u32 {
        self.alpha_keys.get(key).map_or(0, |k| k.1)
    }

    fn colour_frame(&self, key: usize) -> u32 {
        self.colour_keys.get(key).map_or(0, |k| k.1)
    }

    /// `computeAlphaRate`.
    fn compute_alpha_rate(&mut self) {
        let target = self.alpha_target;
        if self.alpha_frame(target) == 0 {
            self.alpha_rate = 0.0;
            return;
        }
        let delta = self.alpha_keys[target].0 - self.alpha_keys[target - 1].0;
        let time = self.alpha_keys[target]
            .1
            .wrapping_sub(self.alpha_keys[target - 1].1);
        self.alpha_rate = delta / time as f32;
    }

    /// `computeColorRate`.
    fn compute_colour_rate(&mut self) {
        let target = self.colour_target;
        if self.colour_frame(target) == 0 {
            self.colour_rate = [0.0; 3];
            return;
        }
        let time = self.colour_keys[target]
            .1
            .wrapping_sub(self.colour_keys[target - 1].1) as f32;
        for c in 0..3 {
            self.colour_rate[c] =
                (self.colour_keys[target].0[c] - self.colour_keys[target - 1].0[c]) / time;
        }
    }

    /// `isInvisible` as the 1.04 binary has it (0x4dab70), not as the
    /// released source does: no particle dies on its way to a key frame
    /// (an alpha one for ALPHA, as for the colour shaders), and every
    /// channel must pass 0.01 (or 0.99) on its own. The source's test
    /// (alpha under 0.02, the sum of the colours at most 0.06, their
    /// product over 0.95) kills a particle fading in from zero alpha on
    /// its first update: `NukeShockwave`'s cloud.
    fn is_invisible(&self, shader: Shader) -> bool {
        let [r, g, b] = self.colour;
        match shader {
            Shader::Additive => {
                self.colour_frame(self.colour_target) == 0 && r < 0.01 && g < 0.01 && b < 0.01
            }
            Shader::Alpha => self.alpha_frame(self.alpha_target) == 0 && self.alpha < 0.01,
            Shader::AlphaTest => false,
            Shader::Multiply => {
                self.colour_frame(self.colour_target) == 0 && r > 0.99 && g > 0.99 && b > 0.99
            }
            Shader::Invalid => true,
        }
    }

    /// `Particle::update`: false when it dies.
    fn update(&mut self, shader: Shader, drift: [f32; 3], frame: u32) -> bool {
        for i in 0..3 {
            self.vel[i] += self.accel[i];
            self.vel[i] *= self.vel_damping;
        }
        for i in 0..3 {
            self.pos[i] += self.vel[i] + drift[i];
        }
        self.angle_z += self.angular_rate_z;
        self.angular_rate_z *= self.angular_damping;
        if self.up_towards_emitter {
            // angleBetween((0, 1), towards the particle) + PI.
            let d = [self.pos[0] - self.emitter[0], self.pos[1] - self.emitter[1]];
            let l = (d[0] * d[0] + d[1] * d[1]).sqrt();
            let between = if l > 0.0 {
                (d[1] / l).clamp(-1.0, 1.0).acos()
            } else {
                0.0
            };
            self.angle_z = between + std::f32::consts::PI;
        }
        self.size += self.size_rate;
        self.size_rate *= self.size_rate_damping;
        let age = frame.wrapping_sub(self.created);
        if shader != Shader::Additive {
            self.alpha += self.alpha_rate;
            if self.alpha_target < MAX_KEYFRAMES && self.alpha_keys[self.alpha_target].1 != 0 {
                if age >= self.alpha_keys[self.alpha_target].1 {
                    self.alpha = self.alpha_keys[self.alpha_target].0;
                    self.alpha_target += 1;
                    self.compute_alpha_rate();
                }
            } else {
                self.alpha_rate = 0.0;
            }
            self.alpha = self.alpha.clamp(0.0, 1.0);
        }
        for c in 0..3 {
            self.colour[c] += self.colour_rate[c];
        }
        if self.colour_target < MAX_KEYFRAMES && self.colour_keys[self.colour_target].1 != 0 {
            if age >= self.colour_keys[self.colour_target].1 {
                self.colour_target += 1;
                self.compute_colour_rate();
            }
        } else {
            self.colour_rate = [0.0; 3];
        }
        for c in &mut self.colour {
            *c += self.colour_scale;
        }
        // The original tests red where it means green, so a negative
        // green stays.
        let [r, g, b] = &mut self.colour;
        *r = r.clamp(0.0, 1.0);
        if *r < 0.0 {
            *g = 0.0;
        } else if *g > 1.0 {
            *g = 1.0;
        }
        *b = b.clamp(0.0, 1.0);
        self.accel = [0.0; 3];
        if self.lifetime_left != 0 {
            self.lifetime_left -= 1;
            if self.lifetime_left == 0 {
                return false;
            }
        }
        !self.is_invisible(shader)
    }
}

/// What a system follows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Attach {
    None,
    /// An object, by id: its transform times the local one
    /// (`attachToObject`).
    Object(u32),
    /// The same, through the object's drawable (`attachToDrawable`): it
    /// stops while the drawable is fully obscured by the shroud.
    Drawable(u32),
}

/// `ParticleSystem`.
#[derive(Debug, Clone)]
struct System {
    template: usize,
    local: Rows,
    local_identity: bool,
    transform: Rows,
    identity: bool,
    attach: Attach,
    /// Follows a particle of another system.
    controlled: bool,
    control_pos: Option<[f32; 3]>,
    pos: [f32; 3],
    last_pos: [f32; 3],
    first_pos: bool,
    delay_left: u32,
    burst_delay_left: u32,
    lifetime_left: u32,
    forever: bool,
    stopped: bool,
    destroyed: bool,
    size_bonus: f32,
    colour_scale: Range,
    /// `m_velCoeff` and `m_countCoeff`: a tread or tire draw's scaling of
    /// the initial velocity and the burst count.
    vel_coeff: [f32; 3],
    count_coeff: f32,
    /// `m_sizeCoeff`: a truck's dust grows with its speed.
    size_coeff: f32,
    slave: Option<u32>,
    master: Option<u32>,
    particles: Vec<Particle>,
    /// `m_personalityStore`: the next added particle's personality.
    personality_store: u32,
    /// `setEmissionVolumeSphereRadius` / `setEmissionVolumeCylinderRadius`:
    /// the system's own copy of its template's volume radius, once set.
    volume_radius: Option<f32>,
}

impl System {
    /// `ParticleSystem::addParticle`: the particle joins the list's tail
    /// and takes the next personality.
    fn add(&mut self, mut p: Particle) {
        p.personality = self.personality_store;
        self.personality_store = self.personality_store.wrapping_add(1);
        self.particles.push(p);
    }
}

/// A particle to draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sprite {
    pub pos: [f32; 3],
    pub size: f32,
    pub colour: [f32; 4],
    pub angle: f32,
    pub ground_aligned: bool,
    pub texture: Option<u32>,
    pub shader: Shader,
    /// The part of the texture drawn: left, top, width and height
    /// (`PointGroupClass`'s frame grid cell).
    pub uv: [f32; 4],
}

/// The whole texture.
pub const WHOLE_TEXTURE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// `ParticleSystemManager`.
pub struct ParticleSystems {
    templates: Vec<Template>,
    by_name: HashMap<Vec<u8>, usize>,
    /// Each template's texture, once looked up.
    textures: Vec<Option<Option<u32>>>,
    systems: BTreeMap<u32, System>,
    next_id: u32,
    /// `m_allParticleSystemList`: the systems in the order each was
    /// added (`friend_addParticleSystem` ends the constructor, so a slave,
    /// made in its master's, comes first), which is their update order.
    order: Vec<u32>,
    pub rng: Rng,
    frame: u32,
    particle_count: usize,
    /// `m_maxParticleCount`: past it a new particle first deletes the
    /// oldest particles of lower priorities (`createParticle`).
    pub max_particles: usize,
    /// `getMinDynamicParticlePriority`: lower priorities make no
    /// particles. Retail with dynamic LOD off forces the VeryHigh level,
    /// whose `MinParticlePriority` is WEAPON_EXPLOSION.
    pub min_priority: usize,
    /// The creation order of the next particle.
    next_seq: u64,
    /// `m_particleScale`.
    pub particle_scale: f32,
    /// The objects whose drawables are fully obscured by the local
    /// player's shroud: systems attached to the drawables make no
    /// particles.
    pub obscured: std::collections::HashSet<u32>,
}

fn transform_point(m: &Rows, p: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
}

fn rotate_vector(m: &Rows, p: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2])
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 0.0 {
        v.map(|c| c / l)
    } else {
        v
    }
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// `computePointOnUnitSphere`.
fn unit_sphere(rng: &mut Rng) -> [f32; 3] {
    loop {
        let p = [
            rng.real(-1.0, 1.0),
            rng.real(-1.0, 1.0),
            rng.real(-1.0, 1.0),
        ];
        if p != [0.0; 3] {
            return normalize(p);
        }
    }
}

impl ParticleSystems {
    pub fn new(templates: Vec<Template>) -> Self {
        let by_name = templates
            .iter()
            .enumerate()
            .map(|(i, t)| (t.name.to_ascii_uppercase(), i))
            .collect();
        Self {
            textures: vec![None; templates.len()],
            templates,
            by_name,
            systems: BTreeMap::new(),
            next_id: 0,
            order: Vec::new(),
            rng: Rng::new(0x5eed_1234_abcd),
            frame: 0,
            particle_count: 0,
            max_particles: 2500,
            min_priority: 1,
            next_seq: 0,
            particle_scale: 1.0,
            obscured: std::collections::HashSet::new(),
        }
    }

    pub fn template_count(&self) -> usize {
        self.templates.len()
    }

    /// `findTemplate`.
    pub fn find(&self, name: &[u8]) -> Option<usize> {
        self.by_name.get(&name.to_ascii_uppercase()).copied()
    }

    pub fn system_count(&self) -> usize {
        self.systems.len()
    }

    pub fn particle_count(&self) -> usize {
        self.particle_count
    }

    /// Each priority list's length (`m_allParticlesHead[i]`), index 0
    /// unused, for the `OXIDE_HOUR_PARTICLE_COUNTS=2` log.
    pub fn priority_counts(&self) -> [usize; PRIORITY_NAMES.len()] {
        let mut c = [0; PRIORITY_NAMES.len()];
        for s in self.systems.values() {
            c[self.templates[s.template].priority] += s.particles.len();
        }
        c
    }

    /// Every run of one system's particles along each priority list, in
    /// creation order: (priority, template name, length), as retail's
    /// `PDUMP` log walks them.
    pub fn priority_runs(&self) -> Vec<(usize, &[u8], usize)> {
        let mut all: Vec<(usize, u64, u32)> = self
            .systems
            .iter()
            .flat_map(|(&id, s)| {
                let pr = self.templates[s.template].priority;
                s.particles.iter().map(move |p| (pr, p.seq, id))
            })
            .collect();
        all.sort_unstable();
        let mut runs: Vec<(usize, &[u8], usize)> = Vec::new();
        let mut last: Option<(usize, u32)> = None;
        for (pr, _, id) in all {
            if last == Some((pr, id)) {
                runs.last_mut().expect("run").2 += 1;
            } else {
                let name = self.templates[self.systems[&id].template].name.as_slice();
                runs.push((pr, name, 1));
                last = Some((pr, id));
            }
        }
        runs
    }

    /// Each particle of priority `priority`, oldest first: its template's
    /// name, position, size and colour (`OXIDE_HOUR_PARTICLE_POS`).
    pub fn priority_particles(&self, priority: usize) -> Vec<PriorityParticle<'_>> {
        let mut all: Vec<(u64, PriorityParticle<'_>)> = self
            .systems
            .values()
            .filter(|s| self.templates[s.template].priority == priority)
            .flat_map(|s| {
                let name = self.templates[s.template].name.as_slice();
                s.particles
                    .iter()
                    .map(move |p| (p.seq, (name, p.pos, p.size, p.colour)))
            })
            .collect();
        all.sort_unstable_by_key(|p| p.0);
        all.into_iter().map(|(_, p)| p).collect()
    }

    /// Each particle of priority `priority`, oldest first, as one line of
    /// its life and colour state: lifetime left, creation frame, alpha,
    /// alpha rate, colour, colour rate and size rate
    /// (`OXIDE_HOUR_PARTICLE_STATE`, beside `retail_screenshots.sh`'s
    /// `PPOS_OFFS` dump).
    pub fn priority_particle_states(&self, priority: usize) -> Vec<String> {
        let mut all: Vec<(u64, String)> = self
            .systems
            .values()
            .filter(|s| self.templates[s.template].priority == priority)
            .flat_map(|s| {
                let name = String::from_utf8_lossy(&self.templates[s.template].name).into_owned();
                s.particles.iter().map(move |p| {
                    (
                        p.seq,
                        format!(
                            "{name} left {} created {} alpha {} {} colour {} {} {} rate {} {} {} size {} {}",
                            p.lifetime_left,
                            p.created,
                            p.alpha,
                            p.alpha_rate,
                            p.colour[0],
                            p.colour[1],
                            p.colour[2],
                            p.colour_rate[0],
                            p.colour_rate[1],
                            p.colour_rate[2],
                            p.size,
                            p.size_rate
                        ),
                    )
                })
            })
            .collect();
        all.sort_unstable_by_key(|p| p.0);
        all.into_iter().map(|(_, p)| p).collect()
    }

    /// Looks up the textures of the templates used since the last call.
    pub fn resolve_textures(&mut self, texture: &mut dyn FnMut(&[u8]) -> Option<u32>) {
        for (t, slot) in self.templates.iter().zip(&mut self.textures) {
            if slot.is_none() && t.used {
                // A smudge samples no texture (SMUDGE.tga is no file).
                *slot = Some(if is_smudge(&t.texture) {
                    None
                } else {
                    texture(&t.texture)
                });
            }
        }
    }

    /// `createParticleSystem` with its slave system.
    pub fn create(&mut self, template: usize) -> u32 {
        self.make(template, true)
    }

    fn make(&mut self, template: usize, create_slaves: bool) -> u32 {
        self.next_id += 1;
        let id = self.next_id;
        self.templates[template].used = true;
        let t = &self.templates[template];
        let delay = t.initial_delay.value(&mut self.rng) as u32;
        let slave_name = (create_slaves && !t.slave.is_empty()).then(|| t.slave.clone());
        let system = System {
            template,
            local: IDENTITY,
            local_identity: true,
            transform: IDENTITY,
            identity: true,
            attach: Attach::None,
            controlled: false,
            control_pos: None,
            pos: [0.0; 3],
            last_pos: [0.0; 3],
            first_pos: true,
            delay_left: delay,
            burst_delay_left: 0,
            lifetime_left: t.system_lifetime,
            forever: t.system_lifetime == 0,
            stopped: false,
            destroyed: false,
            size_bonus: 0.0,
            vel_coeff: [1.0; 3],
            count_coeff: 1.0,
            size_coeff: 1.0,
            colour_scale: Range {
                low: t.colour_scale.low / 255.0,
                high: t.colour_scale.high / 255.0,
            },
            slave: None,
            master: None,
            particles: Vec::new(),
            personality_store: 0,
            volume_radius: None,
        };
        self.systems.insert(id, system);
        if let Some(slave) = slave_name.and_then(|n| self.find(&n)) {
            let slave_id = self.make(slave, false);
            if let Some(s) = self.systems.get_mut(&slave_id) {
                s.master = Some(id);
            }
            if let Some(s) = self.systems.get_mut(&id) {
                s.slave = Some(slave_id);
            }
        }
        self.order.push(id);
        id
    }

    /// `setLocalTransform`.
    pub fn set_local_transform(&mut self, id: u32, rows: Rows) {
        if let Some(s) = self.systems.get_mut(&id) {
            s.local = rows;
            s.local_identity = false;
        }
    }

    /// `setPosition`: the local transform's translation.
    pub fn set_position(&mut self, id: u32, pos: [f32; 3]) {
        if let Some(s) = self.systems.get_mut(&id) {
            for i in 0..3 {
                s.local[i][3] = pos[i];
            }
            s.local_identity = false;
        }
    }

    /// `rotateLocalTransformX/Y/Z`: about an axis of the local frame.
    pub fn rotate_local(&mut self, id: u32, axis: usize, angle: f32) {
        if angle == 0.0 {
            return;
        }
        if let Some(s) = self.systems.get_mut(&id) {
            let (sin, cos) = angle.sin_cos();
            let mut r = IDENTITY;
            let (a, b) = match axis {
                0 => (1, 2),
                1 => (2, 0),
                _ => (0, 1),
            };
            r[a][a] = cos;
            r[a][b] = -sin;
            r[b][a] = sin;
            r[b][b] = cos;
            s.local = multiply(&s.local, &r);
            s.local_identity = false;
        }
    }

    pub fn attach(&mut self, id: u32, attach: Attach) {
        if let Some(s) = self.systems.get_mut(&id) {
            s.attach = attach;
        }
    }

    /// `setInitialDelay`.
    pub fn set_initial_delay(&mut self, id: u32, frames: u32) {
        if let Some(s) = self.systems.get_mut(&id) {
            s.delay_left = frames;
        }
    }

    /// `setVelocityMultiplier`.
    pub fn set_velocity_multiplier(&mut self, id: u32, coeff: [f32; 3]) {
        if let Some(s) = self.systems.get_mut(&id) {
            s.vel_coeff = coeff;
        }
    }

    /// `setBurstCountMultiplier`.
    pub fn set_burst_count_multiplier(&mut self, id: u32, coeff: f32) {
        if let Some(s) = self.systems.get_mut(&id) {
            s.count_coeff = coeff;
        }
    }

    /// `trigger`: the next update bursts (`m_burstDelayLeft` and
    /// `m_delayLeft` to 0).
    pub fn trigger(&mut self, id: u32) {
        if let Some(s) = self.systems.get_mut(&id) {
            s.burst_delay_left = 0;
            s.delay_left = 0;
        }
    }

    /// `setSizeMultiplier`.
    pub fn set_size_multiplier(&mut self, id: u32, coeff: f32) {
        if let Some(s) = self.systems.get_mut(&id) {
            s.size_coeff = coeff;
        }
    }

    /// `findParticleSystem` and, for a sphere or cylinder volume,
    /// `setEmissionVolumeSphereRadius` / `setEmissionVolumeCylinderRadius`.
    /// False when the system is gone.
    pub fn set_emission_volume_radius(&mut self, id: u32, radius: f32) -> bool {
        let Some(s) = self.systems.get_mut(&id) else {
            return false;
        };
        if matches!(
            self.templates[s.template].volume_type,
            VolumeType::Sphere | VolumeType::Cylinder
        ) {
            s.volume_radius = Some(radius);
        }
        true
    }

    /// `stop` / `start`.
    pub fn set_stopped(&mut self, id: u32, stopped: bool) {
        if let Some(s) = self.systems.get_mut(&id) {
            s.stopped = stopped;
        }
    }

    /// `destroy`: no more bursts; it goes once its particles have.
    pub fn destroy(&mut self, id: u32) {
        if let Some(s) = self.systems.get_mut(&id) {
            s.destroyed = true;
            if let Some(slave) = s.slave {
                if let Some(s) = self.systems.get_mut(&slave) {
                    s.destroyed = true;
                }
            }
        }
    }

    /// `computeParticlePosition`.
    fn particle_position(t: &Template, radius: Option<f32>, rng: &mut Rng, scale: f32) -> [f32; 3] {
        let mut v = t.volume;
        if let Some(r) = radius {
            v[0] = r;
        }
        let v = &v;
        let mut pos = [0.0; 3];
        let line = |rng: &mut Rng| {
            let tt = rng.real(0.0, 1.0);
            [0, 1, 2].map(|i| v[i] + tt * (v[3 + i] - v[i]))
        };
        match t.volume_type {
            VolumeType::Cylinder => {
                let angle = rng.real(0.0, 2.0 * std::f32::consts::PI);
                let radius = if t.hollow { v[0] } else { rng.real(0.0, v[0]) };
                let half = v[1] / 2.0;
                pos = [
                    radius * angle.cos(),
                    radius * angle.sin(),
                    rng.real(-half, half),
                ];
            }
            VolumeType::Sphere => {
                let radius = if t.hollow { v[0] } else { rng.real(0.0, v[0]) };
                pos = unit_sphere(rng).map(|c| c * radius);
            }
            VolumeType::Box if !t.hollow => {
                pos = [0, 1, 2].map(|i| rng.real(-v[i], v[i]));
            }
            // The hollow box falls through to the line, as the original's
            // `break` sits in the solid branch.
            VolumeType::Box | VolumeType::Line => pos = line(rng),
            VolumeType::Point | VolumeType::Invalid => {}
        }
        pos.map(|c| c * (0.5 + scale / 2.0))
    }

    /// `computeParticleVelocity`.
    fn particle_velocity(t: &Template, rng: &mut Rng, pos: [f32; 3]) -> [f32; 3] {
        let v = &t.velocity;
        match t.velocity_type {
            VelocityType::Ortho => [v[0].value(rng), v[1].value(rng), v[2].value(rng)],
            VelocityType::Cylindrical => {
                let radial = v[0].value(rng);
                let angle = rng.real(0.0, 2.0 * std::f32::consts::PI);
                [radial * angle.cos(), radial * angle.sin(), v[1].value(rng)]
            }
            VelocityType::Outward => {
                let speed = v[0].value(rng);
                let other = v[1].value(rng);
                match t.volume_type {
                    VolumeType::Cylinder => {
                        let l = (pos[0] * pos[0] + pos[1] * pos[1]).sqrt();
                        let disk = if l > 0.0 {
                            [pos[0] / l, pos[1] / l]
                        } else {
                            [0.0, 0.0]
                        };
                        [speed * disk[0], speed * disk[1], other]
                    }
                    VolumeType::Box | VolumeType::Sphere => normalize(pos).map(|c| c * speed),
                    VolumeType::Line => {
                        let along = normalize([
                            t.volume[3] - t.volume[0],
                            t.volume[4] - t.volume[1],
                            t.volume[5] - t.volume[2],
                        ]);
                        let perp = cross([0.0, 0.0, 1.0], along);
                        let up = cross(along, perp);
                        [0, 1, 2].map(|i| speed * perp[i] + other * up[i])
                    }
                    VolumeType::Point => unit_sphere(rng).map(|c| c * speed),
                    VolumeType::Invalid => [0.0; 3],
                }
            }
            VelocityType::Spherical => {
                let speed = v[0].value(rng);
                unit_sphere(rng).map(|c| c * speed)
            }
            VelocityType::Hemispherical => {
                let speed = v[0].value(rng);
                let dir = loop {
                    let d = [rng.real(-1.0, 1.0), rng.real(-1.0, 1.0), rng.real(0.0, 1.0)];
                    if d != [0.0; 3] {
                        break normalize(d);
                    }
                };
                dir.map(|c| c * speed)
            }
            VelocityType::Invalid => [0.0; 3],
        }
    }

    /// `generateParticleInfo`.
    fn particle_info(
        t: &Template,
        s: &mut System,
        rng: &mut Rng,
        scale: f32,
        number: usize,
        count: usize,
    ) -> ParticleInfo {
        let mut pos = Self::particle_position(t, s.volume_radius, rng, scale);
        let mut vel = Self::particle_velocity(t, rng, pos);
        for (v, k) in vel.iter_mut().zip(s.vel_coeff) {
            *v *= k * (0.5 + scale / 2.0);
        }
        if !s.identity {
            if s.first_pos {
                s.last_pos = s.pos;
                s.first_pos = false;
            }
            let k = 1.0 - number as f32 / count as f32;
            let p = transform_point(&s.transform, pos);
            pos = [0, 1, 2].map(|i| p[i] - k * (s.pos[i] - s.last_pos[i]));
            vel = rotate_vector(&s.transform, vel);
        }
        let mut alpha = [(0.0, 0); MAX_KEYFRAMES];
        for (out, key) in alpha.iter_mut().zip(&t.alpha) {
            *out = (key.0.value(rng), key.1);
        }
        let mut info = ParticleInfo {
            pos,
            vel,
            vel_damping: t.velocity_damping.value(rng),
            angular_damping: t.angular_damping.value(rng),
            angle_z: t.angle_z.value(rng),
            angular_rate_z: t.angular_rate_z.value(rng),
            lifetime: t.lifetime.value(rng) as u32,
            size: t.size.value(rng) * s.size_coeff * scale,
            size_rate: t.size_rate.value(rng) * s.size_coeff * scale,
            size_rate_damping: t.size_rate_damping.value(rng),
            alpha,
            colour: t.colour,
            colour_scale: 0.0,
            emitter: transform_point(&s.transform, [0.0; 3]),
        };
        info.size += s.size_bonus;
        s.size_bonus += t.start_size_rate.value(rng);
        if s.size_bonus != 0.0 {
            s.size_bonus = s.size_bonus.min(MAX_SIZE_BONUS);
        }
        info.colour_scale = s.colour_scale.value(rng);
        info
    }

    /// `ParticleSystemManager::update`: each system in the order made, then
    /// its particles. `object` gives an attached object's transform, or
    /// `None` once it has gone; `ground` the terrain's height.
    /// `ParticleSystem::createParticle`'s gate for a particle of
    /// `priority`; true when it may be made, its count already taken.
    /// `cur` is the system being updated, out of `systems`.
    ///
    /// Past `m_maxParticleCount` (strictly: the count may reach the cap
    /// plus one), `removeOldestParticles` deletes the oldest particles of
    /// the lower priorities, one for each in excess, but its unsigned
    /// countdown wraps, so its result never equals the excess and the new
    /// particle is refused all the same.
    #[allow(clippy::too_many_arguments)]
    fn admit(
        systems: &mut BTreeMap<u32, System>,
        templates: &[Template],
        cur: (u32, &mut System),
        count: &mut usize,
        max: usize,
        min_priority: usize,
        priority: usize,
    ) -> bool {
        if priority < min_priority {
            return false;
        }
        if priority != PRIORITY_NAMES.len() - 1 {
            if *count > max {
                for _ in 0..*count - max {
                    Self::remove_oldest(systems, templates, (cur.0, &mut *cur.1), count, priority);
                }
                return false;
            }
            if max == 0 {
                return false;
            }
        }
        *count += 1;
        true
    }

    /// One pass of `removeOldestParticles`' loop: deletes the head of the
    /// lowest non-empty priority list below `cap`, the oldest particle of
    /// the systems of that priority.
    fn remove_oldest(
        systems: &mut BTreeMap<u32, System>,
        templates: &[Template],
        cur: (u32, &mut System),
        count: &mut usize,
        cap: usize,
    ) {
        let key = |s: &System| {
            let pr = templates[s.template].priority;
            (pr < cap)
                .then(|| s.particles.first().map(|p| (pr, p.seq)))
                .flatten()
        };
        let mut best: Option<((usize, u64), Option<u32>)> = key(cur.1).map(|k| (k, None));
        for (&id, s) in systems.iter() {
            if let Some(k) = key(s) {
                if best.is_none_or(|(b, _)| k < b) {
                    best = Some((k, Some(id)));
                }
            }
        }
        let Some((_, victim)) = best else {
            return;
        };
        let sys = match victim {
            Some(id) => systems.get_mut(&id).expect("victim"),
            None => &mut *cur.1,
        };
        let p = sys.particles.remove(0);
        *count -= 1;
        // `~Particle`: the system it carried is destroyed.
        if let Some(c) = p.controls {
            let sys = if c == cur.0 {
                Some(&mut *cur.1)
            } else {
                systems.get_mut(&c)
            };
            if let Some(c) = sys {
                c.controlled = false;
                c.destroyed = true;
            }
        }
    }

    /// `ParticleSystemManager::update`: `object` gives an attached
    /// object's transform, and whether the object is fogged or shrouded
    /// for the local player (`getShroudedStatus(localPlayerIndex) >=
    /// OBJECTSHROUD_FOGGED`), or `None` once it is gone.
    pub fn update(
        &mut self,
        object: &dyn Fn(u32) -> Option<(Rows, bool)>,
        ground: &dyn Fn(f32, f32) -> f32,
    ) {
        self.frame += 1;
        let frame = self.frame;
        let mut new_controlled: Vec<(u64, usize)> = Vec::new();
        let mut slave_particles: Vec<(u32, ParticleInfo, u64)> = Vec::new();
        let mut destroy: Vec<u32> = Vec::new();
        // `ParticleSystemManager::update` walks the list as it grows: a
        // system made during the pass (a particle's attached system)
        // updates in it too, after the others.
        let systems = &self.systems;
        self.order.retain(|id| systems.contains_key(id));
        let mut next = 0;
        while next < self.order.len() {
            let id = self.order[next];
            next += 1;
            let Some(mut s) = self.systems.remove(&id) else {
                continue;
            };
            let t = &self.templates[s.template];
            new_controlled.clear();
            slave_particles.clear();
            destroy.clear();
            let keep = 'update: {
                if s.delay_left > 0 {
                    s.delay_left -= 1;
                    break 'update true;
                }
                let mut parent = None;
                // `ParticleSystem::update`: a system on a drawable stops
                // while the drawable is fully obscured by the shroud; one
                // on an object, while the object is fogged or shrouded
                // for the local player (off the map it always is).
                let mut shrouded = false;
                if let Attach::Object(o) | Attach::Drawable(o) = s.attach {
                    match object(o) {
                        Some((rows, object_shrouded)) => {
                            shrouded = match s.attach {
                                Attach::Drawable(_) => self.obscured.contains(&o),
                                _ => object_shrouded,
                            };
                            s.last_pos = s.pos;
                            s.pos = [rows[0][3], rows[1][3], rows[2][3]];
                            parent = Some(rows);
                        }
                        None => {
                            s.attach = Attach::None;
                            s.destroyed = true;
                        }
                    }
                }
                if let Some(p) = parent {
                    s.transform = if s.local_identity {
                        p
                    } else {
                        multiply(&p, &s.local)
                    };
                    s.identity = false;
                } else if !s.local_identity {
                    s.transform = s.local;
                    s.identity = false;
                } else {
                    s.identity = true;
                }
                if s.controlled {
                    if let Some(c) = s.control_pos {
                        for i in 0..3 {
                            s.transform[i][3] = c[i];
                        }
                        s.identity = false;
                        s.last_pos = s.pos;
                        s.pos = c;
                    }
                }
                if !s.destroyed
                    && (s.forever || s.lifetime_left > 0)
                    && !s.stopped
                    && !shrouded
                    && s.master.is_none()
                {
                    if s.burst_delay_left == 0 {
                        // `count *= m_countCoeff` on the whole count.
                        let whole = t.burst_count.value(&mut self.rng).trunc().max(0.0);
                        let count = (whole * s.count_coeff) as usize;
                        for i in 0..count {
                            let info = Self::particle_info(
                                t,
                                &mut s,
                                &mut self.rng,
                                self.particle_scale,
                                i,
                                count,
                            );
                            if t.emit_above_ground_only
                                && info.pos[2] < ground(info.pos[0], info.pos[1])
                            {
                                continue;
                            }
                            if !Self::admit(
                                &mut self.systems,
                                &self.templates,
                                (id, &mut s),
                                &mut self.particle_count,
                                self.max_particles,
                                self.min_priority,
                                t.priority,
                            ) {
                                continue;
                            }
                            let mut p = Particle::new(&info, frame, t.up_towards_emitter);
                            p.seq = self.next_seq;
                            self.next_seq += 1;
                            s.add(p);
                            if !t.attached.is_empty() {
                                if let Some(&a) = self.by_name.get(&t.attached.to_ascii_uppercase())
                                {
                                    new_controlled.push((self.next_seq - 1, a));
                                }
                            }
                            if let Some(slave) = s.slave {
                                if let Some(slave_t) = self.systems.get(&slave).map(|x| x.template)
                                {
                                    let mut merged = Self::particle_info(
                                        t,
                                        &mut s,
                                        &mut self.rng,
                                        self.particle_scale,
                                        1,
                                        1,
                                    );
                                    let st = &self.templates[slave_t];
                                    let mut slave_s = self.systems.remove(&slave).expect("slave");
                                    let info = Self::particle_info(
                                        st,
                                        &mut slave_s,
                                        &mut self.rng,
                                        self.particle_scale,
                                        1,
                                        1,
                                    );
                                    self.systems.insert(slave, slave_s);
                                    merged.lifetime = info.lifetime;
                                    merged.size *= info.size;
                                    merged.size_rate *= info.size_rate;
                                    merged.size_rate_damping *= info.size_rate_damping;
                                    merged.angle_z = info.angle_z;
                                    merged.angular_rate_z = info.angular_rate_z;
                                    merged.angular_damping = info.angular_damping;
                                    merged.alpha = info.alpha;
                                    merged.colour = info.colour;
                                    merged.colour_scale = info.colour_scale;
                                    for i in 0..3 {
                                        merged.pos[i] += st.slave_offset[i];
                                    }
                                    // The slave's particle passes the same
                                    // gate, at the master's priority.
                                    if Self::admit(
                                        &mut self.systems,
                                        &self.templates,
                                        (id, &mut s),
                                        &mut self.particle_count,
                                        self.max_particles,
                                        self.min_priority,
                                        t.priority,
                                    ) {
                                        slave_particles.push((slave, merged, self.next_seq));
                                        self.next_seq += 1;
                                    }
                                }
                            }
                        }
                        s.burst_delay_left = t.burst_delay.value(&mut self.rng) as u32;
                    } else {
                        s.burst_delay_left -= 1;
                    }
                }
                let drift = t.drift;
                let shader = t.shader;
                let gravity = t.gravity;
                // Systems made for new particles follow them from now on.
                // They are made before the particles' first update: one
                // that dies in it takes its system with it.
                for (seq, template) in std::mem::take(&mut new_controlled) {
                    let child = self.make(template, true);
                    // A particle the cap deleted since took its system with it.
                    let p = s.particles.iter_mut().find(|p| p.seq == seq);
                    if let Some(c) = self.systems.get_mut(&child) {
                        c.controlled = p.is_some();
                        c.destroyed = p.is_none();
                        c.control_pos = p.as_ref().map(|p| p.pos);
                    }
                    if let Some(p) = p {
                        p.controls = Some(child);
                    }
                }
                let before = s.particles.len();
                s.particles.retain_mut(|p| {
                    if gravity != 0.0 {
                        p.accel[2] += gravity;
                    }
                    let alive = p.update(shader, drift, frame);
                    if !alive {
                        if let Some(c) = p.controls {
                            destroy.push(c);
                        }
                    }
                    alive
                });
                self.particle_count -= before - s.particles.len();
                if s.destroyed && s.particles.is_empty() {
                    break 'update false;
                }
                if !s.forever {
                    if s.lifetime_left > 0 {
                        s.lifetime_left -= 1;
                    }
                    if !s.particles.is_empty() {
                        break 'update true;
                    }
                    if s.lifetime_left == 0 {
                        break 'update false;
                    }
                }
                true
            };
            for p in &s.particles {
                if let Some(c) = p.controls {
                    if let Some(c) = self.systems.get_mut(&c) {
                        c.control_pos = Some(p.pos);
                    }
                }
            }
            for c in destroy.drain(..) {
                if let Some(c) = self.systems.get_mut(&c) {
                    c.controlled = false;
                    c.destroyed = true;
                }
            }
            for (slave, info, seq) in slave_particles.drain(..) {
                if let Some(sl) = self.systems.get_mut(&slave) {
                    let up = self.templates[sl.template].up_towards_emitter;
                    let mut p = Particle::new(&info, frame, up);
                    p.seq = seq;
                    sl.add(p);
                } else {
                    self.particle_count -= 1;
                }
            }
            if keep {
                self.systems.insert(id, s);
            } else {
                self.particle_count -= s.particles.len();
                for p in &s.particles {
                    if let Some(c) = p.controls {
                        if let Some(c) = self.systems.get_mut(&c) {
                            c.controlled = false;
                            c.destroyed = true;
                        }
                    }
                }
                if let Some(slave) = s.slave {
                    if let Some(sl) = self.systems.get_mut(&slave) {
                        sl.master = None;
                        sl.destroyed = true;
                    }
                }
            }
        }
    }

    /// Every live particle that draws as a sprite, system by system. A
    /// streak system draws its particles as a ribbon ([`Self::ribbons`])
    /// once it has two; one alone draws as a point (W3DParticleSys.cpp:257).
    pub fn sprites(&self, out: &mut Vec<Sprite>) {
        for s in self.systems.values() {
            let t = &self.templates[s.template];
            if !matches!(t.kind, Kind::Particle | Kind::Streak | Kind::VolumeParticle)
                || t.shader == Shader::Invalid
                || is_smudge(&t.texture)
                || (t.kind == Kind::Streak && s.particles.len() >= 2)
            {
                continue;
            }
            for p in &s.particles {
                if p.size <= 0.0 {
                    continue;
                }
                out.push(Sprite {
                    pos: p.pos,
                    size: p.size,
                    colour: [p.colour[0], p.colour[1], p.colour[2], p.alpha],
                    angle: p.angle_z,
                    ground_aligned: t.ground_aligned,
                    texture: self.textures[s.template].flatten(),
                    shader: t.shader,
                    uv: WHOLE_TEXTURE,
                });
            }
        }
    }

    /// Each streak system with two particles or more, as
    /// `doParticles` hands it to its `StreakLineClass`: the particles in
    /// list order with their sizes, colours and personalities.
    pub fn ribbons(&self, out: &mut Vec<crate::streak_line::Ribbon>) {
        use crate::render3d::DecalBlend;
        for s in self.systems.values() {
            let t = &self.templates[s.template];
            if t.kind != Kind::Streak || s.particles.len() < 2 || is_smudge(&t.texture) {
                continue;
            }
            // The sprite shaders' blends; alpha test draws alpha-blended.
            let blend = match t.shader {
                Shader::Invalid => continue,
                Shader::Additive => DecalBlend::Additive,
                Shader::Alpha | Shader::AlphaTest => DecalBlend::Alpha,
                Shader::Multiply => DecalBlend::Multiply,
            };
            out.push(crate::streak_line::Ribbon {
                points: s.particles.iter().map(|p| p.pos).collect(),
                widths: s.particles.iter().map(|p| p.size).collect(),
                colours: s
                    .particles
                    .iter()
                    .map(|p| [p.colour[0], p.colour[1], p.colour[2], p.alpha])
                    .collect(),
                personalities: s.particles.iter().map(|p| p.personality).collect(),
                texture: self.textures[s.template].flatten(),
                blend,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INI: &[u8] = b"ParticleSystem Puff\r
  Priority = WEAPON_EXPLOSION\r
  Shader = ALPHA\r
  Type = PARTICLE\r
  ParticleName = EXSmokNew1.tga\r
  VelocityDamping = 1.00 1.00\r
  AngularDamping = 1.00 1.00\r
  Lifetime = 10.00 10.00\r
  SystemLifetime = 2\r
  Size = 2.00 2.00\r
  SizeRate = 1.00 1.00\r
  SizeRateDamping = 1.00 1.00\r
  Alpha1 = 0.00 0.00 0\r
  Alpha2 = 1.00 1.00 4\r
  Alpha3 = 0.00 0.00 8\r
  Color1 = R:255 G:128 B:0 0\r
  Color2 = R:0 G:0 B:0 0\r
  BurstDelay = 5.00 5.00\r
  BurstCount = 3.00 3.00\r
  DriftVelocity = X:0.00 Y:0.00 Z:1.00\r
  VelocityType = ORTHO\r
  VelOrthoX = 2.00 2.00\r
  VelOrthoY = 0.00 0.00\r
  VelOrthoZ = 0.00 0.00\r
  VolumeType = POINT\r
End\r
";

    #[test]
    fn templates_parse_their_fields() {
        let mut templates = Vec::new();
        parse_templates(INI, &mut templates);
        assert_eq!(templates.len(), 1);
        let t = &templates[0];
        assert_eq!(t.name, b"Puff");
        assert_eq!(t.shader, Shader::Alpha);
        assert_eq!(t.kind, Kind::Particle);
        assert_eq!(t.priority, 1);
        assert_eq!(t.texture, b"EXSmokNew1.tga");
        assert_eq!(
            t.alpha[1],
            (
                Range {
                    low: 1.0,
                    high: 1.0
                },
                4
            )
        );
        assert_eq!(t.colour[0], ([1.0, 128.0 / 255.0, 0.0], 0));
        assert_eq!(t.drift, [0.0, 0.0, 1.0]);
        assert_eq!(t.velocity_type, VelocityType::Ortho);
        assert_eq!(
            t.velocity[0],
            Range {
                low: 2.0,
                high: 2.0
            }
        );
        assert_eq!(t.system_lifetime, 2);
    }

    /// A system whose `ParticleName` starts with `SMUD` (the Microwave
    /// Tank's MicrowaveEmitter, `SMUDGE.tga`, which no archive holds) is a
    /// smudge: its particles live but draw neither as sprites nor as a
    /// streak, and it looks up no texture. Before, each drew as a white
    /// square. Only the exact bytes `SMUD` count, as retail's `DWORD`
    /// compare.
    #[test]
    fn a_smudge_system_draws_nothing_and_loads_no_texture() {
        for kind in ["PARTICLE", "STREAK"] {
            let smudge = String::from_utf8_lossy(INI)
                .replace("Type = PARTICLE", &format!("Type = {kind}"))
                .replace("EXSmokNew1.tga", "SMUDGE.tga");
            let mut templates = Vec::new();
            parse_templates(smudge.as_bytes(), &mut templates);
            let mut systems = ParticleSystems::new(templates);
            let id = systems.create(0);
            let mut asked = Vec::new();
            systems.resolve_textures(&mut |name| {
                asked.push(name.to_vec());
                Some(7)
            });
            assert!(asked.is_empty(), "{kind}");
            systems.set_position(id, [10.0, 20.0, 30.0]);
            let none = |_: u32| None;
            let flat = |_: f32, _: f32| 0.0;
            for _ in 0..4 {
                systems.update(&none, &flat);
            }
            assert!(systems.systems.values().any(|s| !s.particles.is_empty()));
            let (mut sprites, mut ribbons) = (Vec::new(), Vec::new());
            systems.sprites(&mut sprites);
            systems.ribbons(&mut ribbons);
            assert!(sprites.is_empty() && ribbons.is_empty(), "{kind}");
        }
        assert!(is_smudge(b"SMUDGE.tga"));
        assert!(!is_smudge(b"smudge.tga"));
        assert!(!is_smudge(b"EXSmokNew1.tga"));
    }

    /// A `STREAK` system of two particles or more draws one ribbon through
    /// them in list order, each with its personality, and no sprites; one
    /// particle alone draws as a point (W3DParticleSys.cpp:257).
    #[test]
    fn a_streak_system_draws_a_ribbon_once_it_has_two_particles() {
        let streak = String::from_utf8_lossy(INI)
            .replace("Type = PARTICLE", "Type = STREAK")
            .replace("Shader = ALPHA", "Shader = ADDITIVE")
            .replace("BurstCount = 3.00 3.00", "BurstCount = 1.00 1.00")
            .replace("BurstDelay = 5.00 5.00", "BurstDelay = 0.00 0.00");
        let mut templates = Vec::new();
        parse_templates(streak.as_bytes(), &mut templates);
        assert_eq!(templates[0].kind, Kind::Streak);
        let mut systems = ParticleSystems::new(templates);
        let id = systems.create(0);
        systems.resolve_textures(&mut |_| Some(7));
        systems.set_position(id, [10.0, 20.0, 30.0]);
        let none = |_: u32| None;
        let flat = |_: f32, _: f32| 0.0;
        systems.update(&none, &flat);
        let (mut sprites, mut ribbons) = (Vec::new(), Vec::new());
        systems.sprites(&mut sprites);
        systems.ribbons(&mut ribbons);
        assert_eq!((sprites.len(), ribbons.len()), (1, 0));
        for _ in 0..3 {
            systems.update(&none, &flat);
        }
        sprites.clear();
        systems.sprites(&mut sprites);
        systems.ribbons(&mut ribbons);
        assert!(sprites.is_empty());
        assert_eq!(ribbons.len(), 1);
        let r = &ribbons[0];
        assert!(r.points.len() >= 2);
        assert_eq!(
            r.personalities,
            (0..r.points.len() as u32).collect::<Vec<_>>()
        );
        assert_eq!(r.widths.len(), r.points.len());
        assert_eq!(r.texture, Some(7));
        assert_eq!(r.blend, crate::render3d::DecalBlend::Additive);
        // The oldest particle comes first: it has drifted furthest.
        assert!(r.points[0][2] > r.points[r.points.len() - 1][2]);
    }

    /// A template with no `Priority` line is `PARTICLE_PRIORITY_LOWEST`
    /// (`ParticleSystemInfo::ParticleSystemInfo`), so the minimum priority
    /// lets it make particles: ShockWave's TankStruckERASmoke and
    /// TankStruckERAparks, which an upgraded tank's damage FX plays.
    /// `FirestormDynamicGeometryInfoUpdate` widens its systems' sphere or
    /// cylinder volumes to the firestorm's radius; a point volume keeps its
    /// own, and a system that is gone reports so.
    #[test]
    fn a_systems_own_volume_radius_places_its_particles() {
        let sphere = String::from_utf8_lossy(INI)
            .replace(
                "VolumeType = POINT",
                "VolumeType = SPHERE\r\n  VolSphereRadius = 1.00\r\n  IsHollow = Yes",
            )
            .replace("ParticleSystem Puff", "ParticleSystem Storm")
            .replace("VelOrthoX = 2.00 2.00", "VelOrthoX = 0.00 0.00")
            .replace(
                "DriftVelocity = X:0.00 Y:0.00 Z:1.00",
                "DriftVelocity = X:0.00 Y:0.00 Z:0.00",
            );
        let mut templates = Vec::new();
        parse_templates(sphere.as_bytes(), &mut templates);
        parse_templates(INI, &mut templates);
        let mut systems = ParticleSystems::new(templates);
        let (plain, wide, point) = (systems.create(0), systems.create(0), systems.create(1));
        for id in [plain, wide, point] {
            systems.set_position(id, [0.0; 3]);
        }
        assert!(systems.set_emission_volume_radius(wide, 30.0));
        assert!(systems.set_emission_volume_radius(point, 30.0));
        assert_eq!(systems.systems[&point].volume_radius, None);
        systems.update(&|_: u32| None, &|_: f32, _: f32| 0.0);
        let farthest = |id: u32| {
            systems.systems[&id]
                .particles
                .iter()
                .map(|p| (p.pos[0] * p.pos[0] + p.pos[1] * p.pos[1] + p.pos[2] * p.pos[2]).sqrt())
                .fold(0.0f32, f32::max)
        };
        assert!((farthest(plain) - 1.0).abs() < 1e-3, "{}", farthest(plain));
        assert!((farthest(wide) - 30.0).abs() < 1e-2, "{}", farthest(wide));
        assert!(!systems.set_emission_volume_radius(9999, 30.0));
    }

    #[test]
    fn a_template_without_a_priority_is_the_lowest_and_makes_particles() {
        let unset = String::from_utf8_lossy(INI).replace("  Priority = WEAPON_EXPLOSION\r\n", "");
        assert!(!unset.contains("Priority"));
        let mut templates = Vec::new();
        parse_templates(unset.as_bytes(), &mut templates);
        assert_eq!(templates[0].priority, 1);
        let mut systems = ParticleSystems::new(templates);
        let id = systems.create(0);
        systems.set_position(id, [0.0; 3]);
        systems.update(&|_: u32| None, &|_: f32, _: f32| 0.0);
        assert_eq!(systems.particle_count(), 3);
    }

    /// `NukeShockwave` fades in from zero alpha over 40 frames: 0.015 after
    /// its first update. The released source's `isInvisible` (alpha under
    /// 0.02) would kill it there; the 1.04 binary waits for the last alpha
    /// key, and its B-52 strike leaves the cloud.
    #[test]
    fn a_particle_fading_in_from_zero_alpha_lives() {
        let slow = String::from_utf8_lossy(INI)
            .replace("Alpha2 = 1.00 1.00 4", "Alpha2 = 0.60 0.60 40")
            .replace("Alpha3 = 0.00 0.00 8", "Alpha3 = 0.00 0.00 600")
            .replace("Lifetime = 10.00 10.00", "Lifetime = 600.00 600.00");
        let mut templates = Vec::new();
        parse_templates(slow.as_bytes(), &mut templates);
        let mut systems = ParticleSystems::new(templates);
        let id = systems.create(0);
        systems.set_position(id, [0.0; 3]);
        let none = |_: u32| None;
        let flat = |_: f32, _: f32| 0.0;
        systems.update(&none, &flat);
        assert_eq!(systems.particle_count(), 3);
        for _ in 0..100 {
            systems.update(&none, &flat);
        }
        assert!(systems.particle_count() >= 3);
    }

    #[test]
    fn invisibility_tests_each_channel_once_the_keys_are_done() {
        let info = ParticleInfo::default();
        let mut p = Particle::new(&info, 0, false);
        p.alpha = 0.005;
        assert!(p.is_invisible(Shader::Alpha));
        p.alpha_keys[1] = (0.6, 40);
        p.alpha_target = 1;
        assert!(!p.is_invisible(Shader::Alpha));
        // Additive: black only when every channel is under 0.01.
        p.colour = [0.02, 0.0, 0.0];
        assert!(!p.is_invisible(Shader::Additive));
        p.colour = [0.009, 0.009, 0.009];
        assert!(p.is_invisible(Shader::Additive));
        // Multiply: white only when every channel is over 0.99.
        p.colour = [1.0, 1.0, 0.98];
        assert!(!p.is_invisible(Shader::Multiply));
        p.colour = [0.995; 3];
        assert!(p.is_invisible(Shader::Multiply));
        assert!(!p.is_invisible(Shader::AlphaTest));
    }

    /// `createParticle` past `m_maxParticleCount`: the count may reach the
    /// cap plus one; past that a particle deletes the oldest particles of
    /// lower priorities and is refused, so a CRITICAL burst at the cap
    /// makes every other particle, each in place of an older one.
    #[test]
    fn the_cap_trades_old_low_priority_particles_for_critical_ones() {
        let low = String::from_utf8_lossy(INI)
            .replace("BurstCount = 3.00 3.00", "BurstCount = 4.00 4.00")
            .replace("Lifetime = 10.00 10.00", "Lifetime = 100.00 100.00")
            .replace("Shader = ALPHA", "Shader = ALPHA_TEST");
        let critical = low
            .replace("ParticleSystem Puff", "ParticleSystem Cloud")
            .replace("Priority = WEAPON_EXPLOSION", "Priority = CRITICAL")
            .replace("BurstCount = 4.00 4.00", "BurstCount = 6.00 6.00");
        let mut templates = Vec::new();
        parse_templates(low.as_bytes(), &mut templates);
        parse_templates(critical.as_bytes(), &mut templates);
        let mut systems = ParticleSystems::new(templates);
        systems.max_particles = 4;
        let none = |_: u32| None;
        let flat = |_: f32, _: f32| 0.0;
        let puff = systems.create(0);
        systems.set_position(puff, [0.0; 3]);
        systems.update(&none, &flat);
        assert_eq!(systems.particle_count(), 4);
        let cloud = systems.create(1);
        systems.set_position(cloud, [0.0; 3]);
        systems.update(&none, &flat);
        // Six tries: made (5), refused after deleting one (4), made (5),
        // refused (4), made (5), refused (4).
        assert_eq!(systems.particle_count(), 4);
        let live = |s: &ParticleSystems, id: u32| s.systems[&id].particles.len();
        assert_eq!(live(&systems, cloud), 3);
        assert_eq!(live(&systems, puff), 1);
        // The oldest went first.
        let seqs: Vec<u64> = systems.systems[&puff]
            .particles
            .iter()
            .map(|p| p.seq)
            .collect();
        assert_eq!(seqs, [3]);
        // A lower priority makes the one particle up to the cap plus one;
        // past it there is nothing below it to delete, and it is refused.
        let more = systems.create(0);
        systems.set_position(more, [0.0; 3]);
        systems.update(&none, &flat);
        assert_eq!(live(&systems, cloud), 3);
        assert_eq!(live(&systems, more), 1);
        assert_eq!(systems.particle_count(), 5);
    }

    #[test]
    fn particles_move_grow_and_fade_through_their_keys() {
        let mut templates = Vec::new();
        parse_templates(INI, &mut templates);
        let mut systems = ParticleSystems::new(templates);
        let id = systems.create(0);
        systems.resolve_textures(&mut |_| Some(7));
        systems.set_position(id, [10.0, 20.0, 30.0]);
        let none = |_: u32| None;
        let flat = |_: f32, _: f32| 0.0;
        systems.update(&none, &flat);
        // One burst of three, moved once.
        let mut sprites = Vec::new();
        systems.sprites(&mut sprites);
        assert_eq!(sprites.len(), 3);
        let s = sprites[0];
        assert_eq!(s.pos, [12.0, 20.0, 31.0]);
        assert_eq!(s.size, 3.0);
        assert_eq!(s.texture, Some(7));
        // Alpha climbs a quarter a frame to its second key at frame 4.
        assert!((s.colour[3] - 0.25).abs() < 1e-6);
        for _ in 0..3 {
            systems.update(&none, &flat);
        }
        sprites.clear();
        systems.sprites(&mut sprites);
        assert!((sprites[0].colour[3] - 1.0).abs() < 1e-6);
        // The system's lifetime of two frames has run out; its particles
        // die at ten frames, and the system with them.
        for _ in 0..6 {
            systems.update(&none, &flat);
        }
        assert_eq!(systems.particle_count(), 0);
        systems.update(&none, &flat);
        assert_eq!(systems.system_count(), 0);
    }

    #[test]
    fn a_system_on_a_drawable_obscured_by_the_shroud_makes_no_particles() {
        let mut templates = Vec::new();
        parse_templates(INI, &mut templates);
        let mut systems = ParticleSystems::new(templates);
        let id = systems.create(0);
        systems.attach(id, Attach::Drawable(5));
        let at = |_: u32| Some((IDENTITY, false));
        let flat = |_: f32, _: f32| 0.0;
        systems.obscured.insert(5);
        systems.update(&at, &flat);
        assert_eq!(systems.particle_count(), 0);
        systems.obscured.clear();
        systems.update(&at, &flat);
        assert_eq!(systems.particle_count(), 3);
    }
    /// `ParticleSystem::update`: a system on an object checks the
    /// object's own shroud status, not its drawable's; debris flung off
    /// the map (no partition cells, so shrouded) stops making particles,
    /// whatever the drawable shows.
    #[test]
    fn a_system_on_a_shrouded_object_makes_no_particles() {
        let mut templates = Vec::new();
        parse_templates(INI, &mut templates);
        let mut systems = ParticleSystems::new(templates);
        let id = systems.create(0);
        systems.attach(id, Attach::Object(5));
        let off_map = |_: u32| Some((IDENTITY, true));
        let flat = |_: f32, _: f32| 0.0;
        systems.update(&off_map, &flat);
        assert_eq!(systems.particle_count(), 0);
        // The drawable's state does not matter to an object's system.
        systems.obscured.insert(5);
        let on_map = |_: u32| Some((IDENTITY, false));
        systems.update(&on_map, &flat);
        assert_eq!(systems.particle_count(), 3);
    }
}
