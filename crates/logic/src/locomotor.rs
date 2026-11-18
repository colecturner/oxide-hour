// Based on EA's Locomotor.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Locomotors: the movement an AI module makes from its locomotor
//! templates.
use iron_dunes_core::name_key::NameKey;
use iron_dunes_core::random::Random;
use iron_dunes_data::locomotor::{LocomotorStore, LocomotorTemplate, SURFACE_TYPE_NAMES};

/// `PI` (`BaseType.h`): `3.14159265359f` is the same float.
const PI: f32 = std::f32::consts::PI;

/// `BIGNUM`: no limit.
pub const BIGNUM: f32 = 99_999.0;

/// `DONUT_TIME_DELAY_SECONDS` at 30 frames a second.
pub(crate) const DONUT_TIME_DELAY_FRAMES: u32 = 75;

/// `Locomotor::LocoFlag` bits.
pub const IS_BRAKING: u32 = 1 << 0;
pub const ALLOW_INVALID_POSITION: u32 = 1 << 1;
pub const MAINTAIN_POS_IS_VALID: u32 = 1 << 2;
pub const PRECISE_Z_POS: u32 = 1 << 3;
pub const NO_SLOW_DOWN_AS_APPROACHING_DEST: u32 = 1 << 4;
pub const OVER_WATER: u32 = 1 << 5;
pub const ULTRA_ACCURATE: u32 = 1 << 6;
pub const MOVING_BACKWARDS: u32 = 1 << 7;
pub const DOING_THREE_POINT_TURN: u32 = 1 << 8;
pub const CLIMBING: u32 = 1 << 9;
pub const IS_CLOSE_ENOUGH_DIST_3D: u32 = 1 << 10;
pub const OFFSET_INCREASING: u32 = 1 << 11;

/// `Locomotor`, as its constructor leaves it.
#[derive(Debug, Clone, PartialEq)]
pub struct Locomotor {
    /// The template's name key in the locomotor store.
    pub template: NameKey,
    pub braking_factor: f32,
    pub max_lift: f32,
    pub max_speed: f32,
    pub max_accel: f32,
    pub max_braking: f32,
    pub max_turn_rate: f32,
    /// `LocoFlag` bits.
    pub flags: u32,
    pub close_enough_dist: f32,
    pub preferred_height: f32,
    pub preferred_height_damping: f32,
    /// The wander offset: a random angle within 30 degrees either way.
    pub angle_offset: f32,
    pub offset_increment: f32,
    pub donut_timer: u32,
    /// `m_maintainPos`, valid with `MAINTAIN_POS_IS_VALID`.
    pub maintain_pos: [f32; 3],
}

impl Locomotor {
    /// `Locomotor::Locomotor(const LocomotorTemplate*)`: three logic
    /// random draws, two of them floats.
    pub fn new(key: NameKey, template: &LocomotorTemplate, now: u32, random: &mut Random) -> Self {
        let mut flags = 0;
        if template.is_close_enough_dist_3d {
            flags |= IS_CLOSE_ENOUGH_DIST_3D;
        }
        let angle_offset = random.real_f32(-PI / 6.0, PI / 6.0);
        let offset_increment =
            (PI / 40.0) * (random.real_f32(0.8, 1.2) / template.wander_length_factor);
        if random.inclusive_i32(0, 1) != 0 {
            flags |= OFFSET_INCREASING;
        }
        Self {
            template: key,
            braking_factor: 1.0,
            max_lift: BIGNUM,
            max_speed: BIGNUM,
            max_accel: BIGNUM,
            max_braking: BIGNUM,
            max_turn_rate: BIGNUM,
            flags,
            close_enough_dist: template.close_enough_dist,
            preferred_height: template.preferred_height,
            preferred_height_damping: template.preferred_height_damping,
            angle_offset,
            offset_increment,
            donut_timer: now.wrapping_add(DONUT_TIME_DELAY_FRAMES),
            maintain_pos: [0.0; 3],
        }
    }
}

/// `LocomotorSet`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LocomotorSet {
    pub locomotors: Vec<Locomotor>,
    /// Bits indexed by `SURFACE_TYPE_NAMES`: every locomotor's surfaces.
    pub valid_surfaces: u32,
    pub downhill_only: bool,
}

impl LocomotorSet {
    /// `addLocomotor`, for each template in order (the parser only keeps
    /// templates that exist).
    pub fn add(&mut self, key: NameKey, store: &LocomotorStore, now: u32, random: &mut Random) {
        let Some(template) = store.templates.get(&key) else {
            return;
        };
        let locomotor = Locomotor::new(key, template, now, random);
        self.valid_surfaces |= template.surfaces;
        if template.downhill_only {
            self.downhill_only = true;
        }
        self.locomotors.push(locomotor);
    }
}

/// The bit of a locomotor surface (`LocomotorSurfaceType`).
pub(crate) fn surface(name: &str) -> u32 {
    1 << SURFACE_TYPE_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a surface")
}

/// [`surface`] at compile time, for `surface!`.
pub(crate) const fn surface_const(name: &str) -> u32 {
    match crate::game_logic::const_position(&SURFACE_TYPE_NAMES, name) {
        Some(i) => 1 << i,
        None => panic!("a surface"),
    }
}
