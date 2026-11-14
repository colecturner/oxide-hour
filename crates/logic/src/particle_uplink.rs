// Based on EA's ParticleUplinkCannonUpdate.cpp and .h, LaserUpdate.cpp and
// .h and SpecialPowerModule.cpp; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ParticleUplinkCannonUpdate`: the particle uplink cannon's charge cycle,
//! orbital beam path, scorch marks and damage pulses. The beam drawables,
//! particle systems, sounds and model bones are the client's; the logic
//! state, arming, target movement and damage are here.

use crate::art::condition_bit;
use crate::body::{attempt_damage_shared, DamageInfo};
use crate::module::ModuleState;
use crate::object::{
    new_object, set_position, NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::{objects_in_range_of_position, SightingInfo};
use crate::terrain::ground_height;
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::controlling_player;
use iron_dunes_data::module::{ModuleData, ParticleUplinkCannonUpdateModuleData};
use std::io;

/// `OBJECT_STATUS_SOLD`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;
/// `COMMAND_FIRED_BY_SCRIPT` in `ControlBar.h`.
pub const COMMAND_FIRED_BY_SCRIPT: u32 = 1 << 18;
/// `DISABLED_UNDERPOWERED`, `DISABLED_EMP`, `DISABLED_SUBDUED` and
/// `DISABLED_HACKED`, the types that abort a firing cannon.
const DISABLED_HACKED: u32 = 1;
const DISABLED_EMP: u32 = 2;
const DISABLED_UNDERPOWERED: u32 = 6;
const DISABLED_SUBDUED: u32 = 10;
/// `LOGICFRAMES_PER_SECOND`.
const LOGIC_FRAMES_PER_SECOND: u32 = 30;

/// `PUCStatus`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UplinkStatus {
    #[default]
    Idle,
    Charging,
    Preparing,
    AlmostReady,
    ReadyToFire,
    Prefire,
    Firing,
    Postfire,
    Packing,
}

/// `LaserStatus`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LaserStatus {
    #[default]
    None,
    Born,
    Decaying,
    Dead,
}

/// `ParticleUplinkCannonUpdate`'s logic state. The beam, particle-system and
/// sound identifiers, the cached bone positions and the client-shroud flag
/// are the client's; the widening/decaying scalar is kept because the
/// damage and scorch radii read it.
#[derive(Debug, Clone, PartialEq)]
pub struct Uplink {
    pub status: UplinkStatus,
    pub laser_status: LaserStatus,
    pub invalid_settings: bool,
    /// The object's module with its power, which `onObjectCreated` finds.
    pub special_power_module: Option<usize>,
    pub initial_target_position: [f32; 3],
    pub current_target_position: [f32; 3],
    pub override_target_destination: [f32; 3],
    pub manual_target_mode: bool,
    pub scripted_waypoint_mode: bool,
    pub next_dest_waypoint_id: u32,
    pub scorch_marks_made: u32,
    pub next_scorch_mark_frame: u32,
    pub next_launch_fx_frame: u32,
    pub damage_pulses_made: u32,
    pub next_damage_pulse_frame: u32,
    pub start_attack_frame: u32,
    pub start_decay_frame: u32,
    pub last_driving_click_frame: u32,
    pub second_last_driving_click_frame: u32,
    /// Whether `createOrbitToTargetLaser` made a beam: its name is not
    /// empty and its template resolves. The original guards the beam's
    /// decay and every target/damage effect on finding its drawable.
    pub beam_exists: bool,
    /// `LaserUpdate::m_currentWidthScalar`, from the orbital beam's
    /// widening or decaying.
    pub laser_width_scalar: f32,
    pub laser_widening: bool,
    pub laser_widen_start_frame: u32,
    pub laser_widen_finish_frame: u32,
    pub laser_decaying: bool,
    pub laser_decay_start_frame: u32,
    pub laser_decay_finish_frame: u32,
}

impl Default for Uplink {
    fn default() -> Self {
        Self {
            status: UplinkStatus::default(),
            laser_status: LaserStatus::default(),
            invalid_settings: false,
            special_power_module: None,
            initial_target_position: [0.0; 3],
            current_target_position: [0.0; 3],
            override_target_destination: [0.0; 3],
            manual_target_mode: false,
            scripted_waypoint_mode: false,
            next_dest_waypoint_id: 0,
            scorch_marks_made: 0,
            next_scorch_mark_frame: 0,
            next_launch_fx_frame: 0,
            damage_pulses_made: 0,
            next_damage_pulse_frame: 0,
            start_attack_frame: 0,
            start_decay_frame: 0,
            last_driving_click_frame: 0,
            second_last_driving_click_frame: 0,
            beam_exists: false,
            // `LaserUpdate`'s constructor leaves the scalar at one.
            laser_width_scalar: 1.0,
            laser_widening: false,
            laser_widen_start_frame: 0,
            laser_widen_finish_frame: 0,
            laser_decaying: false,
            laser_decay_start_frame: 0,
            laser_decay_finish_frame: 0,
        }
    }
}

impl Uplink {
    /// `doesSpecialPowerHaveOverridableDestinationActive`: true while a
    /// fired beam is still prefiring, firing or postfiring.
    pub fn has_overridable_destination_active(&self) -> bool {
        matches!(
            self.status,
            UplinkStatus::Prefire | UplinkStatus::Firing | UplinkStatus::Postfire
        )
    }

    /// `isPowerCurrentlyInUse`: the attack has started and its frame has
    /// come.
    pub fn is_power_currently_in_use(&self, now: u32) -> bool {
        self.start_attack_frame != 0 && self.start_attack_frame <= now
    }
}

fn state(list: &ObjectList, object: usize, module: usize) -> &Uplink {
    let ModuleState::Uplink(uplink) = &list.objects[object].modules[module].state else {
        unreachable!("a ParticleUplinkCannonUpdate");
    };
    uplink
}

/// `ParticleUplinkCannonUpdate::onObjectCreated`: without a power its
/// settings are invalid; otherwise it finds the object's special power
/// module for it (the first one whose power is the same). Its connector
/// and laser origin positions and its sounds are only the client's
/// effects'.
pub(crate) fn on_object_created(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    data: &ParticleUplinkCannonUpdateModuleData,
) -> io::Result<()> {
    let o = &mut list.objects[object];
    let found = data.special_power.as_ref().map(|name| {
        o.modules
            .iter()
            .position(|m| matches!(&m.state, ModuleState::SpecialPower(t) if &t.power == name))
    });
    let ModuleState::Uplink(uplink) = &mut o.modules[module].state else {
        unreachable!("a ParticleUplinkCannonUpdate");
    };
    match found {
        None => uplink.invalid_settings = true,
        Some(None) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "a particle cannon without its special power module",
            ))
        }
        Some(Some(m)) => uplink.special_power_module = Some(m),
    }
    Ok(())
}

/// `SpecialPowerModule::setReadyFrame`, which the scripted and automatic
/// branches call before marking the power triggered.
fn set_ready_frame(list: &mut ObjectList, object: usize, power: &[u8], frame: u32) {
    if let Some(timer) = list.objects[object]
        .modules
        .iter_mut()
        .find_map(|m| match &mut m.state {
            ModuleState::SpecialPower(timer) if timer.power == power => Some(timer),
            _ => None,
        })
    {
        timer.available_on_frame = frame;
        timer.paused_on_frame = frame;
    }
}

/// `ParticleUplinkCannonUpdate::setLogicalStatus`: the new status's model
/// conditions, and the laser status the original clears when the cannon
/// packs away. Sounds and client effects are the client's.
fn set_logical_status(uplink: &mut Uplink, conditions: &mut u128, status: UplinkStatus) {
    if uplink.status == status {
        return;
    }
    let (packing, unpacking, deployed) = (
        condition_bit("PACKING"),
        condition_bit("UNPACKING"),
        condition_bit("DEPLOYED"),
    );
    match status {
        UplinkStatus::Idle => {
            *conditions &= !(packing | unpacking | deployed);
        }
        UplinkStatus::Charging => {
            uplink.laser_status = LaserStatus::None;
        }
        UplinkStatus::Preparing => {
            *conditions = (*conditions & !(packing | deployed)) | unpacking;
            uplink.laser_status = LaserStatus::None;
        }
        UplinkStatus::AlmostReady | UplinkStatus::ReadyToFire => {
            *conditions = (*conditions & !(packing | unpacking)) | deployed;
            uplink.laser_status = LaserStatus::None;
        }
        UplinkStatus::Prefire | UplinkStatus::Postfire => {}
        UplinkStatus::Firing => {
            *conditions = (*conditions & !(packing | unpacking)) | deployed;
            uplink.next_launch_fx_frame = 0;
        }
        UplinkStatus::Packing => {
            *conditions = (*conditions & !(unpacking | deployed)) | packing;
        }
    }
    uplink.status = status;
}

/// `ParticleUplinkCannonUpdate::setSpecialPowerOverridableDestination`.
pub fn set_overridable_destination(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    loc: [f32; 3],
) {
    if list.objects[object].disabled_mask != 0 {
        return;
    }
    let ModuleState::Uplink(uplink) = &mut list.objects[object].modules[module].state else {
        unreachable!("a ParticleUplinkCannonUpdate");
    };
    uplink.override_target_destination = loc;
    uplink.manual_target_mode = true;
    uplink.second_last_driving_click_frame = uplink.last_driving_click_frame;
    uplink.last_driving_click_frame = ctx.frame;
}

/// `Object::doSpecialPowerAtLocation`'s manual retarget path: find the
/// object's `ParticleUplinkCannonUpdate` module whose
/// `SpecialPowerTemplate` is `power`, then set its overridable
/// destination. Retail's caller checks that the power's destination is
/// active first; like `setSpecialPowerOverridableDestination` itself, this
/// only refuses a disabled object. A missing module or disabled object
/// changes nothing.
pub fn retarget_manual_destination(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    loc: [f32; 3],
) -> io::Result<bool> {
    let module = (0..list.objects[object].modules.len()).find(|&module| {
        crate::upgrade::module_data(list, ctx, object, module).is_some_and(|data| {
            matches!(
                data,
                ModuleData::ParticleUplinkCannonUpdate(d)
                    if d.special_power.as_deref() == Some(power)
            )
        })
    });
    let Some(module) = module else {
        return Ok(false);
    };
    if list.objects[object].disabled_mask != 0 {
        return Ok(false);
    }
    set_overridable_destination(list, ctx, object, module, loc);
    Ok(true)
}

/// A waypoint and the link the logic random picks from it.
struct WaypointStep {
    id: u32,
    location: [f32; 3],
    next: Option<(u32, [f32; 3])>,
}

/// The waypoint the scripted branch follows: `getWaypointByID`, its links
/// and the logic random link pick. A missing waypoint leaves no move.
fn next_waypoint(ctx: &mut NewObjectContext<'_>, waypoint: usize) -> Option<WaypointStep> {
    let terrain = ctx.terrain?;
    let way = terrain.waypoints.get(waypoint)?;
    let id = way.id;
    let location = way.location;
    let links = way.links.clone();
    let link_count = links.len() as i32;
    let which = ctx.random.inclusive_i32(0, link_count - 1);
    let next = usize::try_from(which)
        .ok()
        .and_then(|i| links.get(i))
        .and_then(|&i| terrain.waypoints.get(i))
        .map(|way| (way.id, way.location));
    Some(WaypointStep { id, location, next })
}

/// `ParticleUplinkCannonUpdate::initiateIntentToDoSpecialPower`. The
/// cannon must hold the power module for the template. A command fired by
/// a script (every command button does this too) uses the automatic
/// `S`-curve, or follows a waypoint path; a manual command drives the beam
/// to the clicked locations. The original marks the power triggered at
/// once, even though the beam may not reach the ground yet.
#[allow(clippy::too_many_arguments)]
pub fn initiate_intent(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &ParticleUplinkCannonUpdateModuleData,
    target_obj: Option<usize>,
    target_pos: Option<[f32; 3]>,
    waypoint: Option<usize>,
    command_options: u32,
) -> io::Result<bool> {
    let Some(power) = data.special_power.as_deref() else {
        return Ok(false);
    };
    let holds_power = list.objects[object]
        .modules
        .iter()
        .any(|m| matches!(&m.state, ModuleState::SpecialPower(t) if t.power == power));
    if !holds_power {
        return Ok(false);
    }
    let now = ctx.frame;
    let source = list.objects[object].position;
    let target = target_pos.or_else(|| target_obj.map(|t| list.objects[t].position));
    let script_fired = command_options & COMMAND_FIRED_BY_SCRIPT != 0;
    let mut uplink = state(list, object, module).clone();
    let mut conditions = list.objects[object].module_conditions;
    if !script_fired {
        // All human players have manual control and drive the beam.
        let pos = target.unwrap_or(source);
        uplink.start_attack_frame = now;
        uplink.laser_status = LaserStatus::None;
        uplink.manual_target_mode = true;
        uplink.initial_target_position = pos;
        uplink.override_target_destination = pos;
        uplink.current_target_position = pos;
    } else if let Some(step) = waypoint.and_then(|way| next_waypoint(ctx, way)) {
        // Script fired with a specific waypoint path: follow it.
        uplink.start_attack_frame = now.max(1);
        uplink.scripted_waypoint_mode = true;
        uplink.laser_status = LaserStatus::None;
        uplink.initial_target_position = step.location;
        uplink.current_target_position = step.location;
        uplink.next_dest_waypoint_id = step.id;
        if let Some((id, pos)) = step.next {
            uplink.next_dest_waypoint_id = id;
            uplink.override_target_destination = pos;
        }
    } else {
        // All computer controlled players have automatic control: the
        // "S" curve.
        let pos = target.unwrap_or(source);
        uplink.initial_target_position = pos;
        uplink.start_attack_frame = now.max(1);
        uplink.laser_status = LaserStatus::None;
    }
    // The scripted and automatic branches set the cannon ready now; the
    // manual branch does not.
    if script_fired {
        set_logical_status(&mut uplink, &mut conditions, UplinkStatus::ReadyToFire);
    }
    uplink.start_decay_frame = uplink
        .start_attack_frame
        .wrapping_add(data.total_firing_frames);
    let location = uplink.initial_target_position;
    list.objects[object].module_conditions = conditions;
    list.objects[object].modules[module].state = ModuleState::Uplink(uplink);
    if script_fired {
        set_ready_frame(list, object, power, now);
    }
    crate::special_power::mark_triggered_at(list, ctx, object, power, Some(location))?;
    Ok(true)
}

/// The width `LaserUpdate::getCurrentLaserRadius` reads: the beam thing's
/// `W3DLaserDraw` outer beam width, halved. A missing template or draw
/// module is zero, as the original's missing draw interface would be.
fn laser_template_width(ctx: &NewObjectContext<'_>, name: &[u8]) -> f32 {
    let Some(index) = ctx.things.find_index(name) else {
        return 0.0;
    };
    for nugget in &ctx.things.templates[index].draw_modules {
        if let ModuleData::W3DLaserDraw(data) = &ctx.things.module_data[nugget.data].data {
            return data.outer_beam_width * 0.5;
        }
    }
    0.0
}

/// `LaserUpdate::clientUpdate`'s widening or decaying scalar.
fn update_laser_width(uplink: &mut Uplink, now: u32) {
    if uplink.laser_status == LaserStatus::Born && uplink.laser_widening {
        let span = uplink
            .laser_widen_finish_frame
            .wrapping_sub(uplink.laser_widen_start_frame);
        if span == 0 {
            uplink.laser_width_scalar = 1.0;
            uplink.laser_widening = false;
        } else {
            let scalar = now.wrapping_sub(uplink.laser_widen_start_frame) as f32 / span as f32;
            uplink.laser_width_scalar = scalar;
            if scalar >= 1.0 {
                uplink.laser_width_scalar = 1.0;
                uplink.laser_widening = false;
            }
        }
    } else if uplink.laser_status == LaserStatus::Decaying && uplink.laser_decaying {
        let span = uplink
            .laser_decay_finish_frame
            .wrapping_sub(uplink.laser_decay_start_frame);
        if span == 0 {
            uplink.laser_width_scalar = 0.0;
        } else {
            let scalar =
                1.0 - now.wrapping_sub(uplink.laser_decay_start_frame) as f32 / span as f32;
            uplink.laser_width_scalar = scalar.max(0.0);
        }
    }
}

/// `Vector2::Normalize` as retail inlines it: scaled by `WWMath::Inv_Sqrt`
/// of the squared length (the fast approximation, not a divide by the
/// root); a zero-length vector stays as it is.
fn normalize2(v: [f32; 2]) -> [f32; 2] {
    let len2 = v[0] * v[0] + v[1] * v[1];
    if len2 == 0.0 {
        v
    } else {
        let oolen = iron_dunes_core::fast_math::inv_sqrt(len2);
        [v[0] * oolen, v[1] * oolen]
    }
}

/// The target position the automatic swath picks this frame, from the
/// building-to-initial-target axis. The arithmetic is retail's
/// (`ParticleUplinkCannonUpdate::update`, 0x69dda3-0x69e196), which keeps
/// more on the x87 stack than the source suggests: the swath's sine is
/// multiplied by the amplitude before anything rounds it to `Real`; the
/// distance to the initial target sums `(dz² + dy²) + dx²`; both
/// normalizes use the fast inverse root; and the angle `acos` returns stays
/// in a register at its 64-bit significand through the negations into
/// `Rotate_Z`, whose cosine is stored as a `Real` and whose sine is
/// multiplied by the distance while still on the stack.
fn swath_position(
    now: u32,
    orbital_birth_frame: u32,
    orbital_death_frame: u32,
    data: &ParticleUplinkCannonUpdateModuleData,
    building: [f32; 3],
    initial: [f32; 3],
) -> [f32; 2] {
    swath_point(
        now,
        orbital_birth_frame,
        orbital_death_frame,
        data.swath_of_death_distance,
        data.swath_of_death_amplitude,
        building,
        initial,
    )
}

fn swath_point(
    now: u32,
    orbital_birth_frame: u32,
    orbital_death_frame: u32,
    swath_of_death_distance: f32,
    swath_of_death_amplitude: f32,
    building: [f32; 3],
    initial: [f32; 3],
) -> [f32; 2] {
    use iron_dunes_core::fast_math::{
        x87_acos_ext, x87_mul_ext, x87_round_to_f32, x87_sin_cos_ext, x87_sin_cos_ext_of,
    };
    let span = orbital_death_frame.wrapping_sub(orbital_birth_frame);
    // A zero-length firing time is malformed data; keep the arithmetic
    // finite rather than letting the original's 0/0 NaN spread through
    // the object's positions.
    let factor = if span == 0 {
        0.0
    } else {
        now.wrapping_sub(orbital_birth_frame) as f32 / span as f32
    };
    let radians = factor * std::f32::consts::TAU - std::f32::consts::PI;
    let cx_distance = factor * swath_of_death_distance - swath_of_death_distance * 0.5;
    let cx_height = x87_mul_ext(swath_of_death_amplitude, x87_sin_cos_ext(radians).0);

    let [dx, dy, dz] = [
        initial[0] - building[0],
        initial[1] - building[1],
        initial[2] - building[2],
    ];
    let current = [
        cx_distance + ((dz * dz + dy * dy) + dx * dx).sqrt(),
        cx_height,
    ];
    let target_distance = (current[0] * current[0] + current[1] * current[1]).sqrt();

    let building_to_target = normalize2([dx, dy]);
    let cartesian = normalize2(current);
    let dot = (cartesian[0] * building_to_target[0] + cartesian[1] * building_to_target[1])
        .clamp(-0.99999, 0.99999);
    let mut angle = x87_acos_ext(dot);
    if building_to_target[1] >= 0.0 {
        angle = angle.neg();
    }
    // `Matrix3D::Scale` then `Rotate_Z(-angle)`, read through `Get_X_Vector`.
    let (sin, cos) = x87_sin_cos_ext_of(angle.neg());
    let cos = x87_round_to_f32(cos.hi, cos.lo);
    [
        target_distance * cos + building[0],
        x87_mul_ext(target_distance, sin) + building[1],
    ]
}

/// The next scorch/damage frame: `birth + made / total * (death - birth)`.
/// The sum is a `Real` before `_ftol` truncates it (`fmul`, `fiadd` of the
/// birth frame, 0x69e5db), so a product a hair under a whole number rounds
/// up to it once the birth frame's digits are in front.
fn next_pulse_frame(birth: u32, death: u32, made: u32, total: u32) -> u32 {
    if total == 0 {
        // The original divides by zero here; its cast of infinity to an
        // unsigned is platform-specific. No further pulse is useful.
        return u32::MAX;
    }
    let factor = made as f32 / total as f32;
    (factor * death.wrapping_sub(birth) as f32 + birth as f32) as i64 as u32
}

/// `ParticleUplinkCannonUpdate::update`, every frame: nothing with invalid
/// settings, sold (a busy sold cannon's going idle is kept, its effects are
/// the client's), under construction or effectively dead. Otherwise the
/// power's ready frame less its ready delay, antenna raising and charging
/// time give its charge status; a started attack runs the orbital beam's
/// birth, swath, widening, scorch marks, damage pulses and decay, then
/// packs the cannon away. Sounds, beams, particle systems and model
/// conditions' visuals are the client's.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &ParticleUplinkCannonUpdateModuleData,
) -> io::Result<u32> {
    let mut uplink = state(list, object, module).clone();
    let mut conditions = list.objects[object].module_conditions;
    if uplink.invalid_settings {
        return Ok(UPDATE_SLEEP_NONE);
    }
    if list.objects[object].status & OBJECT_STATUS_SOLD != 0 {
        if uplink.status != UplinkStatus::Idle {
            set_logical_status(&mut uplink, &mut conditions, UplinkStatus::Idle);
            list.objects[object].module_conditions = conditions;
            list.objects[object].modules[module].state = ModuleState::Uplink(uplink);
        }
        return Ok(UPDATE_SLEEP_NONE);
    }
    if list.objects[object].status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0
        || list.objects[object].effectively_dead
    {
        return Ok(UPDATE_SLEEP_NONE);
    }

    let now = ctx.frame;
    let controlling = controlling_player(list, ctx, object);
    let (ready, ready_frame) = {
        let o = &list.objects[object];
        let m = uplink.special_power_module.expect("a special power module");
        let ModuleState::SpecialPower(timer) = &o.modules[m].state else {
            unreachable!("a special power module");
        };
        let power = ctx
            .special_powers
            .find(&timer.power)
            .expect("a special power template");
        let player = &mut ctx.players.players[controlling];
        let ready = timer.is_ready(power, Some(&mut *player), now)?;
        let ready_frame = if ready {
            now
        } else {
            timer.ready_frame(power, Some(player), o.disabled_mask != 0, now)
        };
        (ready, ready_frame)
    };
    let almost_ready = ready_frame.wrapping_sub(data.ready_delay_frames);
    let raise_antenna = almost_ready.wrapping_sub(data.raise_antenna_frames);
    let begin_charge = raise_antenna.wrapping_sub(data.begin_charge_frames);
    let _ = ready;

    if uplink.start_attack_frame != 0 && uplink.start_attack_frame <= now {
        let disabled = list.objects[object].disabled_mask;
        if uplink.start_decay_frame > now
            && disabled
                & ((1 << DISABLED_UNDERPOWERED)
                    | (1 << DISABLED_EMP)
                    | (1 << DISABLED_SUBDUED)
                    | (1 << DISABLED_HACKED))
                != 0
        {
            // We must end the special power early.
            uplink.start_decay_frame = now;
        }
        let end_decay_frame = uplink
            .start_decay_frame
            .wrapping_add(data.width_grow_frames);
        let orbital_birth_frame = uplink
            .start_attack_frame
            .wrapping_add(data.beam_travel_frames);
        let orbital_decay_start = uplink
            .start_decay_frame
            .wrapping_add(data.beam_travel_frames);
        let orbital_death_frame = orbital_decay_start.wrapping_add(data.width_grow_frames);

        match uplink.laser_status {
            LaserStatus::None => {
                if orbital_birth_frame <= now {
                    // `createOrbitToTargetLaser`: a name that is empty or
                    // does not resolve makes no drawable, so the original
                    // finds no beam on the following frames.
                    uplink.beam_exists = !data.particle_beam_laser_name.is_empty()
                        && ctx
                            .things
                            .find_index(&data.particle_beam_laser_name)
                            .is_some();
                    // `createOrbitToTargetLaser`: the data's growth frames
                    // start the beam at zero width.
                    uplink.laser_status = LaserStatus::Born;
                    uplink.scorch_marks_made = 0;
                    uplink.next_scorch_mark_frame = now;
                    uplink.damage_pulses_made = 0;
                    uplink.next_damage_pulse_frame = now;
                    uplink.laser_width_scalar = if data.width_grow_frames == 0 {
                        1.0
                    } else {
                        0.0
                    };
                    uplink.laser_widening = data.width_grow_frames != 0;
                    uplink.laser_widen_start_frame = now;
                    uplink.laser_widen_finish_frame = now.wrapping_add(data.width_grow_frames);
                    uplink.laser_decaying = false;
                }
            }
            LaserStatus::Born => {
                if uplink.beam_exists && orbital_decay_start <= now {
                    // `LaserUpdate::setDecayFrames`.
                    uplink.laser_status = LaserStatus::Decaying;
                    uplink.laser_width_scalar = 1.0;
                    uplink.laser_widening = false;
                    uplink.laser_decaying = data.width_grow_frames != 0;
                    uplink.laser_decay_start_frame = now;
                    uplink.laser_decay_finish_frame = now.wrapping_add(data.width_grow_frames);
                }
            }
            LaserStatus::Decaying => {
                if uplink.beam_exists && orbital_death_frame <= now {
                    // The client's drawable is destroyed; the logic beam
                    // exists for the same frames.
                    uplink.laser_status = LaserStatus::Dead;
                    uplink.beam_exists = false;
                    uplink.start_attack_frame = 0;
                    uplink.laser_decaying = false;
                    set_logical_status(&mut uplink, &mut conditions, UplinkStatus::Idle);
                }
            }
            LaserStatus::Dead => {}
        }

        if uplink.beam_exists {
            update_laser_width(&mut uplink, now);
        }

        if uplink.beam_exists
            && uplink.start_attack_frame != 0
            && orbital_birth_frame <= now
            && now <= orbital_death_frame
        {
            let building = list.objects[object].position;
            if !uplink.manual_target_mode && !uplink.scripted_waypoint_mode {
                let [x, y] = swath_position(
                    now,
                    orbital_birth_frame,
                    orbital_death_frame,
                    data,
                    building,
                    uplink.initial_target_position,
                );
                uplink.current_target_position[0] = x;
                uplink.current_target_position[1] = y;
                uplink.current_target_position[2] = 0.0;
            } else {
                let mut speed = data.manual_driving_speed;
                if uplink.scripted_waypoint_mode
                    || uplink
                        .last_driving_click_frame
                        .wrapping_sub(uplink.second_last_driving_click_frame)
                        < data.double_click_to_fast_drive_delay
                {
                    // Because we double clicked, use the faster speed.
                    speed = data.manual_fast_driving_speed;
                }
                // Retail multiplies by the rounded reciprocal `1.0f/30`
                // instead of dividing (0x69e069).
                speed *= 1.0 / LOGIC_FRAMES_PER_SECOND as f32;

                let mut vector = [
                    uplink.override_target_destination[0] - uplink.current_target_position[0],
                    uplink.override_target_destination[1] - uplink.current_target_position[1],
                ];
                let vector_z =
                    uplink.override_target_destination[2] - uplink.current_target_position[2];
                let distance =
                    (vector[0] * vector[0] + vector[1] * vector[1] + vector_z * vector_z).sqrt();
                if distance < speed {
                    // Don't overshoot the target point if close.
                    speed = distance;
                    if uplink.scripted_waypoint_mode {
                        if let Some(terrain) = ctx.terrain {
                            if let Some(index) = terrain
                                .waypoints
                                .iter()
                                .position(|w| w.id == uplink.next_dest_waypoint_id)
                            {
                                let links = terrain.waypoints[index].links.clone();
                                let which = ctx.random.inclusive_i32(0, links.len() as i32 - 1);
                                if let Some(&next) =
                                    usize::try_from(which).ok().and_then(|i| links.get(i))
                                {
                                    let way = &terrain.waypoints[next];
                                    uplink.next_dest_waypoint_id = way.id;
                                    uplink.override_target_destination = way.location;
                                }
                            }
                        }
                    }
                }
                let unit = if distance == 0.0 {
                    [0.0, 0.0]
                } else {
                    [vector[0] / distance, vector[1] / distance]
                };
                vector[0] = unit[0] * speed;
                vector[1] = unit[1] * speed;
                uplink.current_target_position[0] += vector[0];
                uplink.current_target_position[1] += vector[1];
            }
            // Regardless of the method, the target's z is the terrain's.
            uplink.current_target_position[2] = ground_height(
                ctx.terrain,
                uplink.current_target_position[0],
                uplink.current_target_position[1],
            );

            let laser_radius = laser_template_width(ctx, &data.particle_beam_laser_name)
                * uplink.laser_width_scalar;
            let damage_radius = laser_radius * data.damage_radius_scalar;

            if uplink.next_scorch_mark_frame <= now {
                uplink.scorch_marks_made += 1;
                // The scorch itself and its client random choice are the
                // client's; its schedule is logic state.
                uplink.next_scorch_mark_frame = next_pulse_frame(
                    orbital_birth_frame,
                    orbital_death_frame,
                    uplink.scorch_marks_made,
                    data.total_scorch_marks,
                );
                if data.reveal_range > 0.0 {
                    let sighting = SightingInfo {
                        location: uplink.current_target_position,
                        how_far: data.reveal_range,
                        for_whom: 1 << controlling,
                        data: 0,
                    };
                    let count = ctx.players.player_count;
                    list.partition.shroud_reveal(&sighting, count, true);
                    list.partition.shroud_reveal(&sighting, count, false);
                }
            }

            if uplink.next_damage_pulse_frame <= now {
                uplink.damage_pulses_made += 1;
                if data.total_damage_pulses != 0 {
                    let total_firing_seconds = data.total_firing_frames / LOGIC_FRAMES_PER_SECOND;
                    let damage_per_pulse = total_firing_seconds as f32 * data.damage_per_second
                        / data.total_damage_pulses as f32;
                    let mut info = DamageInfo {
                        damage_type: data.damage_type,
                        death_type: data.death_type,
                        source: Some(object),
                        amount: damage_per_pulse,
                        kill: false,
                        status_type: 0,
                    };
                    let position = uplink.current_target_position;
                    let targets =
                        objects_in_range_of_position(list, position, damage_radius, |other| {
                            Ok(!list.objects[other].effectively_dead)
                        })?;
                    // One damage info serves every victim, so a highlander
                    // or undead body's bound carries on to those after it
                    // (retail d5-infantry-2v2-island frame 22746: a palm
                    // tree at one hit point zeroes the pulse for the rest).
                    for target in targets {
                        attempt_damage_shared(list, ctx, target, &mut info)?;
                    }
                }
                if !data.damage_pulse_remnant_object_name.is_empty() {
                    if let Some(template) = ctx
                        .things
                        .find_index(&data.damage_pulse_remnant_object_name)
                    {
                        // Fire and forget.
                        let team = list.objects[object].team;
                        let remnant = new_object(list, ctx, template, Some(team), 0)?;
                        set_position(list, ctx, remnant, uplink.current_target_position)?;
                    }
                }
                uplink.next_damage_pulse_frame = next_pulse_frame(
                    orbital_birth_frame,
                    orbital_death_frame,
                    uplink.damage_pulses_made,
                    data.total_damage_pulses,
                );
            }
        }

        if end_decay_frame <= now {
            set_logical_status(&mut uplink, &mut conditions, UplinkStatus::Packing);
        } else if uplink.start_decay_frame <= now {
            set_logical_status(&mut uplink, &mut conditions, UplinkStatus::Postfire);
        } else {
            set_logical_status(&mut uplink, &mut conditions, UplinkStatus::Firing);
        }
    } else if ready_frame <= now {
        set_logical_status(&mut uplink, &mut conditions, UplinkStatus::ReadyToFire);
    } else if almost_ready <= now {
        set_logical_status(&mut uplink, &mut conditions, UplinkStatus::AlmostReady);
    } else if raise_antenna <= now {
        set_logical_status(&mut uplink, &mut conditions, UplinkStatus::Preparing);
    } else if begin_charge <= now {
        set_logical_status(&mut uplink, &mut conditions, UplinkStatus::Charging);
    } else if uplink.status == UplinkStatus::AlmostReady {
        // Stay almost ready.
    } else if uplink.status == UplinkStatus::ReadyToFire {
        // The particle cannon timer has been reset (sabotaged?): pack up.
        set_logical_status(&mut uplink, &mut conditions, UplinkStatus::Packing);
    }

    if uplink.status == UplinkStatus::Firing && uplink.next_launch_fx_frame <= now {
        // The launch FX is the client's; its timer is kept.
        uplink.next_launch_fx_frame = now.wrapping_add(data.frames_between_launch_fx_refresh);
    }

    list.objects[object].module_conditions = conditions;
    list.objects[object].modules[module].state = ModuleState::Uplink(uplink);
    Ok(UPDATE_SLEEP_NONE)
}

#[cfg(test)]
mod tests {
    use super::{next_pulse_frame, swath_point};

    /// Retail 05-01-50: the same cannon's fourteenth damage pulse came at
    /// frame 17292. 13/40 of its 360 frames is 116.99999, which the birth
    /// frame's 17175 rounds up to 17292 as a `Real`; truncating the product
    /// alone gives 17291.
    #[test]
    fn a_pulse_frame_is_summed_before_it_is_truncated() {
        assert_eq!(next_pulse_frame(17175, 17535, 13, 40), 17292);
        assert_eq!(next_pulse_frame(17175, 17535, 12, 40), 17283);
        assert_eq!(next_pulse_frame(17175, 17535, 40, 40), 17535);
    }

    /// Retail 05-01-50, frame 17184: the trail remnant (object 3302) a
    /// Particle Cannon left under its swathing beam stood at
    /// (451FD98E, 451F1C15). Taking the sine and cosine of the angle rounded
    /// to `Real`, as the source reads, gives an x of 451FD98D.
    #[test]
    fn the_swath_keeps_its_angle_on_the_x87_stack() {
        let building = [0x452A_1016, 0x449B_4D57, 0x4120_0000].map(f32::from_bits);
        let initial = [0x451F_A1B6, 0x4525_1034, 0x4120_0000].map(f32::from_bits);
        let at = swath_point(17184, 17175, 17535, 200.0, 50.0, building, initial);
        assert_eq!(at.map(f32::to_bits), [0x451F_D98E, 0x451F_1C15]);
    }
}
