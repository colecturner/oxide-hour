// Based on EA's Locomotor.cpp, Locomotor.h and LocomotorSet.h; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `LocomotorTemplate` and `LocomotorStore`: how units move, read from
//! `Locomotor` blocks.
use crate::fields::{
    parse_acceleration_real, parse_angle_real, parse_angular_velocity_real, parse_bit_string32,
    parse_duration_real, parse_velocity_real, SECONDS_PER_LOGICFRAME_REAL,
};
use oxide_hour_core::name_key::{NameKey, NameKeyGenerator};
use oxide_hour_formats::ini::{FieldParser, Ini, IniErrorKind, IniResult, SEPS};
use std::collections::BTreeMap;

/// `TheLocomotorSurfaceTypeNames`, one per bit of `Surfaces`.
pub const SURFACE_TYPE_NAMES: [&str; 5] = ["GROUND", "WATER", "CLIFF", "AIR", "RUBBLE"];

/// `TheLocomotorBehaviorZNames`.
pub const BEHAVIOR_Z_NAMES: [&str; 8] = [
    "NO_Z_MOTIVE_FORCE",
    "SEA_LEVEL",
    "SURFACE_RELATIVE_HEIGHT",
    "ABSOLUTE_HEIGHT",
    "FIXED_SURFACE_RELATIVE_HEIGHT",
    "FIXED_ABSOLUTE_HEIGHT",
    "FIXED_RELATIVE_TO_GROUND_AND_BUILDINGS",
    "RELATIVE_TO_HIGHEST_LAYER",
];
/// `Z_NO_Z_MOTIVE_FORCE`.
pub const Z_NO_Z_MOTIVE_FORCE: usize = 0;

/// `TheLocomotorAppearanceNames`.
pub const APPEARANCE_NAMES: [&str; 9] = [
    "TWO_LEGS",
    "FOUR_WHEELS",
    "TREADS",
    "HOVER",
    "THRUST",
    "WINGS",
    "CLIMBER",
    "OTHER",
    "MOTORCYCLE",
];
/// `LOCO_THRUST`.
pub const LOCO_THRUST: usize = 4;
/// `LOCO_WINGS`.
pub const LOCO_WINGS: usize = 5;
/// `LOCO_OTHER`.
pub const LOCO_OTHER: usize = 7;

/// `TheLocomotorPriorityNames`.
pub const PRIORITY_NAMES: [&str; 3] = ["MOVES_BACK", "MOVES_MIDDLE", "MOVES_FRONT"];
/// `LOCO_MOVES_MIDDLE`.
pub const LOCO_MOVES_MIDDLE: usize = 1;

/// `BIGNUM`.
pub const BIGNUM: f32 = 99999.0;

/// `LocomotorTemplate`. Speeds are per frame, accelerations per frame
/// squared, turn rates in radians per frame and angles in radians.
#[derive(Debug, Clone, PartialEq)]
pub struct LocomotorTemplate {
    pub name: Vec<u8>,
    /// Bits named by [`SURFACE_TYPE_NAMES`].
    pub surfaces: u32,
    pub max_speed: f32,
    /// Negative until `validate` copies [`Self::max_speed`].
    pub max_speed_damaged: f32,
    pub min_speed: f32,
    pub max_turn_rate: f32,
    pub max_turn_rate_damaged: f32,
    pub acceleration: f32,
    pub acceleration_damaged: f32,
    pub lift: f32,
    pub lift_damaged: f32,
    pub braking: f32,
    pub min_turn_speed: f32,
    pub preferred_height: f32,
    pub preferred_height_damping: f32,
    pub circling_radius: f32,
    pub speed_limit_z: f32,
    /// Per frame.
    pub extra_2d_friction: f32,
    pub max_thrust_angle: f32,
    /// An index into [`BEHAVIOR_Z_NAMES`].
    pub behavior_z: usize,
    /// An index into [`APPEARANCE_NAMES`].
    pub appearance: usize,
    /// An index into [`PRIORITY_NAMES`].
    pub move_priority: usize,
    pub accel_pitch_limit: f32,
    pub decel_pitch_limit: f32,
    pub bounce_kick: f32,
    pub pitch_stiffness: f32,
    pub roll_stiffness: f32,
    pub pitch_damping: f32,
    pub roll_damping: f32,
    pub thrust_roll: f32,
    pub wobble_rate: f32,
    pub min_wobble: f32,
    pub max_wobble: f32,
    pub pitch_by_z_vel_coef: f32,
    pub forward_vel_coef: f32,
    pub lateral_vel_coef: f32,
    pub forward_accel_coef: f32,
    pub lateral_accel_coef: f32,
    pub uniform_axial_damping: f32,
    pub turn_pivot_offset: f32,
    pub apply_2d_friction_when_airborne: bool,
    pub downhill_only: bool,
    pub allow_motive_force_while_airborne: bool,
    pub locomotor_works_when_dead: bool,
    pub airborne_targeting_height: i32,
    pub stick_to_ground: bool,
    pub can_move_backward: bool,
    pub has_suspension: bool,
    pub wheel_turn_angle: f32,
    pub maximum_wheel_extension: f32,
    pub maximum_wheel_compression: f32,
    pub close_enough_dist: f32,
    pub is_close_enough_dist_3d: bool,
    /// Fractional frames.
    pub ultra_accurate_slide_into_place_factor: f32,
    pub wander_width_factor: f32,
    pub wander_length_factor: f32,
    pub wander_about_point_radius: f32,
    pub rudder_correction_degree: f32,
    pub rudder_correction_rate: f32,
    pub elevator_correction_degree: f32,
    pub elevator_correction_rate: f32,
}

impl Default for LocomotorTemplate {
    fn default() -> Self {
        Self {
            name: Vec::new(),
            surfaces: 0,
            max_speed: 0.0,
            max_speed_damaged: -1.0,
            min_speed: 0.0,
            max_turn_rate: 0.0,
            max_turn_rate_damaged: -1.0,
            acceleration: 0.0,
            acceleration_damaged: -1.0,
            lift: 0.0,
            lift_damaged: -1.0,
            braking: BIGNUM,
            min_turn_speed: BIGNUM,
            preferred_height: 0.0,
            preferred_height_damping: 1.0,
            circling_radius: 0.0,
            speed_limit_z: 999999.0,
            extra_2d_friction: 0.0,
            max_thrust_angle: 0.0,
            behavior_z: Z_NO_Z_MOTIVE_FORCE,
            appearance: LOCO_OTHER,
            move_priority: LOCO_MOVES_MIDDLE,
            accel_pitch_limit: 0.0,
            decel_pitch_limit: 0.0,
            bounce_kick: 0.0,
            pitch_stiffness: 0.1,
            roll_stiffness: 0.1,
            pitch_damping: 0.9,
            roll_damping: 0.9,
            thrust_roll: 0.0,
            wobble_rate: 0.0,
            min_wobble: 0.0,
            max_wobble: 0.0,
            pitch_by_z_vel_coef: 0.0,
            forward_vel_coef: 0.0,
            lateral_vel_coef: 0.0,
            forward_accel_coef: 0.0,
            lateral_accel_coef: 0.0,
            uniform_axial_damping: 1.0,
            turn_pivot_offset: 0.0,
            apply_2d_friction_when_airborne: false,
            downhill_only: false,
            allow_motive_force_while_airborne: false,
            locomotor_works_when_dead: false,
            airborne_targeting_height: i32::MAX,
            stick_to_ground: false,
            can_move_backward: false,
            has_suspension: false,
            wheel_turn_angle: 0.0,
            maximum_wheel_extension: 0.0,
            maximum_wheel_compression: 0.0,
            close_enough_dist: 1.0,
            is_close_enough_dist_3d: false,
            ultra_accurate_slide_into_place_factor: 0.0,
            wander_width_factor: 0.0,
            wander_length_factor: 1.0,
            wander_about_point_radius: 0.0,
            rudder_correction_degree: 0.0,
            rudder_correction_rate: 0.0,
            elevator_correction_degree: 0.0,
            elevator_correction_rate: 0.0,
        }
    }
}

impl LocomotorTemplate {
    /// `LocomotorTemplate::validate`: omitted damaged values copy the
    /// undamaged ones, `WINGS` and `THRUST` heal zero speeds, and `THRUST`
    /// with a `ZAxisBehavior` or lift is `INI_INVALID_DATA` (after the
    /// copies above have been made).
    fn validate(&mut self, ini: &Ini<'_>) -> IniResult<()> {
        if self.max_speed_damaged < 0.0 {
            self.max_speed_damaged = self.max_speed;
        }
        if self.max_turn_rate_damaged < 0.0 {
            self.max_turn_rate_damaged = self.max_turn_rate;
        }
        if self.acceleration_damaged < 0.0 {
            self.acceleration_damaged = self.acceleration;
        }
        if self.lift_damaged < 0.0 {
            self.lift_damaged = self.lift;
        }
        if self.appearance == LOCO_WINGS {
            if self.min_speed <= 0.0 {
                self.min_speed = 0.01;
            }
            if self.min_turn_speed <= 0.0 {
                self.min_turn_speed = 0.01;
            }
        }
        if self.appearance == LOCO_THRUST {
            if self.behavior_z != Z_NO_Z_MOTIVE_FORCE
                || self.lift != 0.0
                || self.lift_damaged != 0.0
            {
                return Err(ini.error(
                    IniErrorKind::InvalidData,
                    "THRUST locomotors may not use ZAxisBehavior or lift",
                ));
            }
            for speed in [
                &mut self.max_speed,
                &mut self.max_speed_damaged,
                &mut self.min_speed,
            ] {
                if *speed <= 0.0 {
                    *speed = 0.01;
                }
            }
        }
        Ok(())
    }
}

/// `LocomotorStore`, keyed by the name key of the template's name.
#[derive(Debug, Clone, Default)]
pub struct LocomotorStore {
    pub templates: BTreeMap<NameKey, LocomotorTemplate>,
}

fn surfaces(ini: &mut Ini<'_>, loco: &mut LocomotorTemplate) -> IniResult<()> {
    parse_bit_string32(ini, &SURFACE_TYPE_NAMES, &mut loco.surfaces)
}

/// `parseFrictionPerSec`: per second, stored per frame.
fn parse_friction_per_sec(ini: &mut Ini<'_>) -> IniResult<f32> {
    Ok(ini.parse_real()? * SECONDS_PER_LOGICFRAME_REAL)
}

type T = LocomotorTemplate;
field!(speed, T, max_speed, parse_velocity_real);
field!(speed_damaged, T, max_speed_damaged, parse_velocity_real);
field!(turn_rate, T, max_turn_rate, parse_angular_velocity_real);
field!(
    turn_rate_damaged,
    T,
    max_turn_rate_damaged,
    parse_angular_velocity_real
);
field!(acceleration, T, acceleration, parse_acceleration_real);
field!(
    acceleration_damaged,
    T,
    acceleration_damaged,
    parse_acceleration_real
);
field!(lift, T, lift, parse_acceleration_real);
field!(lift_damaged, T, lift_damaged, parse_acceleration_real);
field!(braking, T, braking, parse_acceleration_real);
field!(min_speed, T, min_speed, parse_velocity_real);
field!(min_turn_speed, T, min_turn_speed, parse_velocity_real);
field!(preferred_height, T, preferred_height, Ini::parse_real);
field!(
    preferred_height_damping,
    T,
    preferred_height_damping,
    Ini::parse_real
);
field!(circling_radius, T, circling_radius, Ini::parse_real);
field!(
    extra_2d_friction,
    T,
    extra_2d_friction,
    parse_friction_per_sec
);
field!(speed_limit_z, T, speed_limit_z, parse_velocity_real);
field!(max_thrust_angle, T, max_thrust_angle, parse_angle_real);
field!(behavior_z, T, behavior_z, |ini: &mut Ini<'_>| ini
    .parse_index_list(&BEHAVIOR_Z_NAMES));
field!(appearance, T, appearance, |ini: &mut Ini<'_>| ini
    .parse_index_list(&APPEARANCE_NAMES));
field!(move_priority, T, move_priority, |ini: &mut Ini<'_>| ini
    .parse_index_list(&PRIORITY_NAMES));
field!(accel_pitch_limit, T, accel_pitch_limit, parse_angle_real);
field!(decel_pitch_limit, T, decel_pitch_limit, parse_angle_real);
field!(bounce_kick, T, bounce_kick, parse_angular_velocity_real);
field!(pitch_stiffness, T, pitch_stiffness, Ini::parse_real);
field!(roll_stiffness, T, roll_stiffness, Ini::parse_real);
field!(pitch_damping, T, pitch_damping, Ini::parse_real);
field!(roll_damping, T, roll_damping, Ini::parse_real);
field!(thrust_roll, T, thrust_roll, Ini::parse_real);
field!(wobble_rate, T, wobble_rate, Ini::parse_real);
field!(min_wobble, T, min_wobble, Ini::parse_real);
field!(max_wobble, T, max_wobble, Ini::parse_real);
field!(pitch_by_z_vel_coef, T, pitch_by_z_vel_coef, Ini::parse_real);
field!(forward_vel_coef, T, forward_vel_coef, Ini::parse_real);
field!(lateral_vel_coef, T, lateral_vel_coef, Ini::parse_real);
field!(forward_accel_coef, T, forward_accel_coef, Ini::parse_real);
field!(lateral_accel_coef, T, lateral_accel_coef, Ini::parse_real);
field!(
    uniform_axial_damping,
    T,
    uniform_axial_damping,
    Ini::parse_real
);
field!(turn_pivot_offset, T, turn_pivot_offset, Ini::parse_real);
field!(
    apply_2d_friction,
    T,
    apply_2d_friction_when_airborne,
    Ini::parse_bool
);
field!(downhill_only, T, downhill_only, Ini::parse_bool);
field!(
    airborne_motive_force,
    T,
    allow_motive_force_while_airborne,
    Ini::parse_bool
);
field!(
    works_when_dead,
    T,
    locomotor_works_when_dead,
    Ini::parse_bool
);
field!(
    airborne_targeting_height,
    T,
    airborne_targeting_height,
    Ini::parse_int
);
field!(stick_to_ground, T, stick_to_ground, Ini::parse_bool);
field!(can_move_backward, T, can_move_backward, Ini::parse_bool);
field!(has_suspension, T, has_suspension, Ini::parse_bool);
field!(wheel_turn_angle, T, wheel_turn_angle, parse_angle_real);
field!(wheel_extension, T, maximum_wheel_extension, Ini::parse_real);
field!(
    wheel_compression,
    T,
    maximum_wheel_compression,
    Ini::parse_real
);
field!(close_enough_dist, T, close_enough_dist, Ini::parse_real);
field!(close_enough_3d, T, is_close_enough_dist_3d, Ini::parse_bool);
field!(
    slide_into_place,
    T,
    ultra_accurate_slide_into_place_factor,
    parse_duration_real
);
field!(wander_width, T, wander_width_factor, Ini::parse_real);
field!(wander_length, T, wander_length_factor, Ini::parse_real);
field!(wander_radius, T, wander_about_point_radius, Ini::parse_real);
field!(rudder_degree, T, rudder_correction_degree, Ini::parse_real);
field!(rudder_rate, T, rudder_correction_rate, Ini::parse_real);
field!(
    elevator_degree,
    T,
    elevator_correction_degree,
    Ini::parse_real
);
field!(elevator_rate, T, elevator_correction_rate, Ini::parse_real);

/// `LocomotorTemplate::getFieldParse`.
const FIELDS: &[(&[u8], FieldParser<LocomotorTemplate>)] = &[
    (b"Surfaces", surfaces),
    (b"Speed", speed),
    (b"SpeedDamaged", speed_damaged),
    (b"TurnRate", turn_rate),
    (b"TurnRateDamaged", turn_rate_damaged),
    (b"Acceleration", acceleration),
    (b"AccelerationDamaged", acceleration_damaged),
    (b"Lift", lift),
    (b"LiftDamaged", lift_damaged),
    (b"Braking", braking),
    (b"MinSpeed", min_speed),
    (b"MinTurnSpeed", min_turn_speed),
    (b"PreferredHeight", preferred_height),
    (b"PreferredHeightDamping", preferred_height_damping),
    (b"CirclingRadius", circling_radius),
    (b"Extra2DFriction", extra_2d_friction),
    (b"SpeedLimitZ", speed_limit_z),
    (b"MaxThrustAngle", max_thrust_angle),
    (b"ZAxisBehavior", behavior_z),
    (b"Appearance", appearance),
    (b"GroupMovementPriority", move_priority),
    (b"AccelerationPitchLimit", accel_pitch_limit),
    (b"DecelerationPitchLimit", decel_pitch_limit),
    (b"BounceAmount", bounce_kick),
    (b"PitchStiffness", pitch_stiffness),
    (b"RollStiffness", roll_stiffness),
    (b"PitchDamping", pitch_damping),
    (b"RollDamping", roll_damping),
    (b"ThrustRoll", thrust_roll),
    (b"ThrustWobbleRate", wobble_rate),
    (b"ThrustMinWobble", min_wobble),
    (b"ThrustMaxWobble", max_wobble),
    (b"PitchInDirectionOfZVelFactor", pitch_by_z_vel_coef),
    (b"ForwardVelocityPitchFactor", forward_vel_coef),
    (b"LateralVelocityRollFactor", lateral_vel_coef),
    (b"ForwardAccelerationPitchFactor", forward_accel_coef),
    (b"LateralAccelerationRollFactor", lateral_accel_coef),
    (b"UniformAxialDamping", uniform_axial_damping),
    (b"TurnPivotOffset", turn_pivot_offset),
    (b"Apply2DFrictionWhenAirborne", apply_2d_friction),
    (b"DownhillOnly", downhill_only),
    (b"AllowAirborneMotiveForce", airborne_motive_force),
    (b"LocomotorWorksWhenDead", works_when_dead),
    (b"AirborneTargetingHeight", airborne_targeting_height),
    (b"StickToGround", stick_to_ground),
    (b"CanMoveBackwards", can_move_backward),
    (b"HasSuspension", has_suspension),
    (b"FrontWheelTurnAngle", wheel_turn_angle),
    (b"MaximumWheelExtension", wheel_extension),
    (b"MaximumWheelCompression", wheel_compression),
    (b"CloseEnoughDist", close_enough_dist),
    (b"CloseEnoughDist3D", close_enough_3d),
    (b"SlideIntoPlaceTime", slide_into_place),
    (b"WanderWidthFactor", wander_width),
    (b"WanderLengthFactor", wander_length),
    (b"WanderAboutPointRadius", wander_radius),
    (b"RudderCorrectionDegree", rudder_degree),
    (b"RudderCorrectionRate", rudder_rate),
    (b"ElevatorCorrectionDegree", elevator_degree),
    (b"ElevatorCorrectionRate", elevator_rate),
];

/// `LocomotorStore::parseLocomotorTemplateDefinition`. A new template is
/// stored only when its block and `validate` succeed; a name already
/// defined is read over the stored template in place (taking the new
/// name's spelling), so a failure part-way keeps the fields set so far.
///
/// A map's `INI_LOAD_CREATE_OVERRIDES` of a defined name reads into
/// `newOverride`'s copy of the final override, chained behind it
/// (`reference/ea-Locomotor.cpp:587-638`). `findLocomotorTemplate` and the
/// locomotor sets keep the stored template, but a `Locomotor` holds it as
/// a `LocomotorTemplateOverride` (`ea-Locomotor.h:438`), whose `->` reads
/// `friend_getFinalOverride()`: every getter reads the map's values (1.04
/// `getMaxSpeedForCondition` at 0x604ad0 calls 0x526210 before each
/// field). Every read of a template in the port is a locomotor's, and the
/// store is loaded afresh for each game, where `LocomotorStore::reset`
/// drops the overrides, so the block is read into the stored template in
/// place, as an existing name is. A map's new name is stored as any other.
pub fn parse_definition(
    ini: &mut Ini<'_>,
    store: &mut LocomotorStore,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let key = name_keys.name_to_key(&name);
    if let Some(loco) = store.templates.get_mut(&key) {
        loco.name = name;
        ini.init_from_ini(loco, FIELDS)?;
        return loco.validate(ini);
    }
    let mut loco = LocomotorTemplate {
        name,
        ..LocomotorTemplate::default()
    };
    ini.init_from_ini(&mut loco, FIELDS)?;
    loco.validate(ini)?;
    store.templates.insert(key, loco);
    Ok(())
}
