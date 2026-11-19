// Based on EA's SlowDeathBehavior.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `SlowDeathBehavior`: a dying object picks one of its slow deaths by
//! their probabilities, sinks, runs each phase's effects, and is destroyed
//! at the end. The level of detail's scale for slow deaths is taken as 1;
//! the effects and model conditions are the client's. The helicopter's
//! spiral down, the battle bus's and the jet's crash and the neutron
//! missile's blasts are ported.
use crate::body::{self, wake_module, DamageInfo};
use crate::death::is_die_applicable;
use crate::destroy::destroy_object;
use crate::module::{slow_death, ModuleKind, ModuleState};
use crate::object::{
    layer_for_destination, set_position, NewObjectContext, ObjectList, LAYER_GROUND,
};
use crate::physics::{apply_force, physics_module, ALLOW_BOUNCE, ALLOW_TO_FALL};
use crate::properties::set_disabled;
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::module_data;
use iron_dunes_data::module::{
    BattleBusSlowDeathBehaviorModuleData, BlastInfo, HelicopterSlowDeathBehaviorModuleData,
    JetSlowDeathBehaviorModuleData, ModuleData, NeutronMissileSlowDeathBehaviorModuleData,
    SlowDeathBehaviorModuleData, DISABLED_HELD,
};
use std::io;

const SLOW_DEATH_ACTIVATED: u32 = 1 << 0;
const MIDPOINT_EXECUTED: u32 = 1 << 1;
const FLUNG_INTO_AIR: u32 = 1 << 2;
const BOUNCED: u32 = 1 << 3;

/// `BEGIN_MIDPOINT_RATIO` and `END_MIDPOINT_RATIO`.
const BEGIN_MIDPOINT_RATIO: f32 = 0.35;
const END_MIDPOINT_RATIO: f32 = 0.65;

/// `SDPHASE_INITIAL`, `SDPHASE_MIDPOINT` and `SDPHASE_FINAL`.
const PHASE_INITIAL: usize = 0;
const PHASE_MIDPOINT: usize = 1;
const PHASE_FINAL: usize = 2;

/// `MAX_NEUTRON_BLASTS`.
const MAX_NEUTRON_BLASTS: usize = 9;

/// `TOPPLE_OPTIONS_NO_BOUNCE` and `TOPPLE_OPTIONS_NO_FX`.
const TOPPLE_OPTIONS_NO_BOUNCE: u32 = 1;
const TOPPLE_OPTIONS_NO_FX: u32 = 2;

/// What `attemptDamage` reports of a `DamageInfo`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct DamageOut {
    /// `m_actualDamageDealt`.
    pub dealt: f32,
    /// `m_actualDamageClipped`.
    pub clipped: f32,
}

/// The model condition a slow death gives its drawable, which the client
/// keeps: `EXPLODED_FLAILING` from the fling (`beginSlowDeath`), then
/// `EXPLODED_BOUNCING` once it lands (`update`'s `clearAndSetModelCondition
/// Flags`). A read-only view for the client.
pub fn exploded_condition(state: &SlowDeathState) -> Option<&'static str> {
    if state.flags & SLOW_DEATH_ACTIVATED == 0 || state.flags & FLUNG_INTO_AIR == 0 {
        None
    } else if state.flags & BOUNCED == 0 {
        Some("EXPLODED_FLAILING")
    } else {
        Some("EXPLODED_BOUNCING")
    }
}

/// Whether a slow death has turned the drawable's shadows off: an
/// infantry body that sinks (`beginSlowDeath`: `if (d->m_sinkRate &&
/// obj->isKindOf(KINDOF_INFANTRY))` then `setShadowsEnabled(false)`, so
/// that no shadow floats on the ground over the sinking body). A
/// read-only view for the client.
pub fn shadows_off(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let o = &list.objects[object];
    if !kind_of!(&ctx.things.templates[o.template], "INFANTRY") {
        return false;
    }
    (0..o.modules.len()).any(|m| {
        matches!(&o.modules[m].state, ModuleState::SlowDeath(s) if s.flags & SLOW_DEATH_ACTIVATED != 0)
            && module_data(list, ctx, object, m)
                .and_then(slow_death)
                .is_some_and(|d| d.sink_rate != 0.0)
    })
}

/// `SlowDeathBehavior`'s state.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SlowDeathState {
    pub flags: u32,
    pub sink_frame: u32,
    pub midpoint_frame: u32,
    pub destruction_frame: u32,
    /// `HelicopterSlowDeathBehavior`'s own.
    pub helicopter: HelicopterState,
    /// `BattleBusSlowDeathBehavior`'s own.
    pub battle_bus: BattleBusState,
    /// `JetSlowDeathBehavior`'s own.
    pub jet: JetState,
    /// `NeutronMissileSlowDeathBehavior`'s own.
    pub neutron_missile: NeutronMissileState,
}

/// `NeutronMissileSlowDeathBehavior`'s state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NeutronMissileState {
    /// `m_activationFrame`, or 0 until the first update after activation.
    pub activation_frame: u32,
    /// `m_completedBlasts`, by `BlastInfo` index.
    pub completed_blasts: [bool; MAX_NEUTRON_BLASTS],
    /// `m_completedScorchBlasts`, by `BlastInfo` index.
    pub completed_scorch_blasts: [bool; MAX_NEUTRON_BLASTS],
    /// `m_scorchPlaced`: the first damaging blast has asked the client for
    /// its scorch mark.
    pub scorch_placed: bool,
}

/// `JetSlowDeathBehavior`'s state.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct JetState {
    /// `m_timerDeathFrame`: the frame the secondary OCL is due from, or 0
    /// once it has run (and, as in the original, for a death on frame 0).
    pub timer_death_frame: u32,
    /// `m_timerOnGroundFrame`: the frame it hit the ground, or 0 in the air.
    pub timer_on_ground_frame: u32,
    /// `m_rollRate`: radians a frame, multiplied after each update.
    pub roll_rate: f32,
}

/// `BattleBusSlowDeathBehavior`'s state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BattleBusState {
    pub is_real_death: bool,
    pub is_in_first_death: bool,
    pub ground_check_frame: u32,
    pub penalty_death_frame: u32,
}

/// `HelicopterSlowDeathBehavior`'s state.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HelicopterState {
    /// `m_orbitDirection`: `ORBIT_DIRECTION_LEFT`, 1, or right, -1.
    pub orbit_direction: i32,
    pub forward_angle: f32,
    pub forward_speed: f32,
    /// Radians a frame.
    pub self_spin: f32,
    pub self_spin_towards_max: bool,
    pub last_self_spin_update_frame: u32,
    /// Frames left until the blade flies off.
    pub blade_fly_off_frame: u32,
    pub hit_ground_frame: u32,
}

/// `ORBIT_DIRECTION_LEFT`.
const ORBIT_DIRECTION_LEFT: i32 = 1;

fn unsupported(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

fn state_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut SlowDeathState {
    match &mut list.objects[object].modules[module].state {
        ModuleState::SlowDeath(state) => state,
        _ => unreachable!("a SlowDeathBehavior"),
    }
}

/// `WWMATH_EPSILON` (`reference/ea-wwmath.h:54`), the divisor floor of
/// `WWMath::Div_Safe` under deterministic math.
const WWMATH_EPSILON: f32 = 0.0001;

/// `WWMath::Div_Safe` (`reference/community-wwmath.h:1059-1066`): under
/// deterministic math the divisor is floored to `WWMATH_EPSILON`, so a
/// zero-health object's `0/0` overkill is `0`, not NaN.
fn div_safe(dividend: f32, divisor: f32) -> f32 {
    dividend / divisor.max(WWMATH_EPSILON)
}

/// The `getProbabilityModifier` arithmetic: the overkill percentage of
/// the object's maximum health, times the per-percent bonus, added to the
/// module's probability and clamped to at least 1.
fn modified_probability(
    probability: i32,
    overkill_damage: i32,
    max_health: f32,
    bonus: f32,
) -> i32 {
    let percent = div_safe(overkill_damage as f32, max_health);
    let modifier = (percent * bonus) as i32;
    probability.wrapping_add(modifier).max(1)
}

/// `getProbabilityModifier`: a more spectacular death for more overkill,
/// at least 1.
fn probability_modifier(
    list: &ObjectList,
    object: usize,
    data: &SlowDeathBehaviorModuleData,
    out: DamageOut,
) -> i32 {
    modified_probability(
        data.probability_modifier,
        (out.dealt - out.clipped) as i32,
        body::max_health(&list.objects[object]),
        data.modifier_bonus_per_overkill_percent,
    )
}

/// `calcRandomForce`: a random direction, pitch and size, as a scaled
/// matrix's rotations about Z and Y would leave its X vector.
fn calc_random_force(
    ctx: &mut NewObjectContext<'_>,
    min_mag: f32,
    max_mag: f32,
    min_pitch: f32,
    max_pitch: f32,
) -> [f32; 3] {
    use std::f32::consts::PI;
    let angle = ctx.random.real_f32(-PI, PI);
    let pitch = ctx.random.real_f32(min_pitch, max_pitch);
    let mag = ctx.random.real_f32(min_mag, max_mag);
    crate::physics::random_force_vector(angle, pitch, mag)
}

/// `beginSlowDeath`: once; its frames are drawn from the data, a flung
/// object leaves the ground and takes its force at once, and the others
/// sleep until the first of the frames. A held slave is set free first.
fn begin_slow_death(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &SlowDeathBehaviorModuleData,
) -> io::Result<()> {
    if state_mut(list, object, module).flags & SLOW_DEATH_ACTIVATED != 0 {
        return Ok(());
    }
    let hulk = kind_of!(&ctx.things.templates[list.objects[object].template], "HULK");
    let (mut sink_frame, mut midpoint_frame, mut destruction_frame) = if hulk
        && list.hulk_max_lifetime_override != -1
    {
        // Scripts don't want hulks around, so they start sinking at once.
        (1, 16, 31)
    } else {
        let sink = d.sink_delay + ctx.random.inclusive_i32(0, d.sink_delay_variance as i32) as u32;
        let destruction = d.destruction_delay
            + ctx
                .random
                .inclusive_i32(0, d.destruction_delay_variance as i32) as u32;
        let midpoint = ctx.random.inclusive_i32(
            (BEGIN_MIDPOINT_RATIO * destruction as f32) as i32,
            (END_MIDPOINT_RATIO * destruction as f32) as i32,
        ) as u32;
        (sink, midpoint, destruction)
    };
    let now = ctx.frame;
    let mut flags = SLOW_DEATH_ACTIVATED;
    if d.fling_force > 0.0 {
        // A held one (a Stinger soldier, say) is set free to fly by itself.
        if list.objects[object].disabled_mask & (1 << DISABLED_HELD) != 0 {
            crate::spawn::slaved_update_on_slaver_die(list, ctx, object);
        }
        if let Some(physics) = physics_module(list, ctx, object) {
            const MIN_ALTITUDE: f32 = 1.0;
            let mut pos = list.objects[object].position;
            if crate::ai::height_above_terrain(list, ctx, object)? < MIN_ALTITUDE {
                pos[2] += MIN_ALTITUDE;
                set_position(list, ctx, object, pos)?;
            }
            let force = calc_random_force(
                ctx,
                d.fling_force,
                d.fling_force + d.fling_force_variance,
                d.fling_pitch,
                d.fling_pitch + d.fling_pitch_variance,
            );
            let ModuleState::Physics(p) = &mut list.objects[object].modules[physics].state else {
                unreachable!("a physics module");
            };
            p.flags |= ALLOW_TO_FALL;
            apply_force(list, ctx, object, physics, force);
            let ModuleState::Physics(p) = &mut list.objects[object].modules[physics].state else {
                unreachable!("a physics module");
            };
            p.extra_bounciness = -1.0;
            p.extra_friction = -3.0 * (1.0 / 30.0);
            p.flags |= ALLOW_BOUNCE;
            // `physics->setAngles(orientation, 0, 0)`
            // (`ea-SlowDeathBehavior.cpp:308-309`), not `setOrientation`.
            crate::physics::set_angles_yaw(
                list,
                ctx,
                object,
                iron_dunes_core::fast_math::x87_atan2(force[1], force[0]),
            )?;
            // `getDrawable()->setModelConditionState(EXPLODED_FLAILING)`
            // (`ea-SlowDeathBehavior.cpp:310`): the logic's pristine bones
            // come from the state it picks.
            list.objects[object].module_conditions |=
                crate::art::condition_bit("EXPLODED_FLAILING");
            flags |= FLUNG_INTO_AIR;
        }
        wake_module(list, ctx, object, module, UPDATE_SLEEP_NONE);
    } else {
        let wake = sink_frame.min(destruction_frame).min(midpoint_frame);
        wake_module(list, ctx, object, module, wake);
    }
    sink_frame += now;
    destruction_frame += now;
    midpoint_frame += now;
    let old = *state_mut(list, object, module);
    *state_mut(list, object, module) = SlowDeathState {
        flags,
        sink_frame,
        midpoint_frame,
        destruction_frame,
        ..old
    };
    do_phase_stuff(list, ctx, object, d, PHASE_INITIAL)
}

/// `doPhaseStuff`: a random one of each of the phase's lists. The effects
/// are the client's.
fn do_phase_stuff(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    d: &SlowDeathBehaviorModuleData,
    phase: usize,
) -> io::Result<()> {
    if d.mask_of_loaded_effects == 0 {
        return Ok(());
    }
    let cause = crate::fx_events::FxCause::SlowDeath { phase };
    let size = d.fx[phase].len();
    if size > 0 {
        let index = ctx.random.inclusive_i32(0, size as i32 - 1) as usize;
        // `FXList::doFXObj(fxl, getObject())`.
        crate::fx_events::record_fx_obj(list, ctx, d.fx[phase][index], cause, object, index);
    }
    let size = d.ocls[phase].len();
    if size > 0 {
        let index = ctx.random.inclusive_i32(0, size as i32 - 1) as usize;
        list.fx_events.push(crate::fx_events::FxEvent::Ocl {
            ocl: d.ocls[phase][index],
            cause,
            primary: list.objects[object].id,
            index,
        });
        crate::ocl::create(list, ctx, d.ocls[phase][index], object, None, 0)?;
    }
    let size = d.weapons[phase].len();
    if size > 0 {
        let index = ctx.random.inclusive_i32(0, size as i32 - 1) as usize;
        if let Some(key) = d.weapons[phase][index] {
            list.fx_events.push(crate::fx_events::FxEvent::PhaseWeapon {
                weapon: key,
                cause,
                primary: list.objects[object].id,
                index,
            });
            let weapons = ctx.weapons;
            let template = weapons.get(key).expect("a weapon's template");
            crate::weapon::fire_temp_weapon_at_self(list, ctx, object, template)?;
        }
    }
    Ok(())
}

/// `update`: while flung, its frames wait for it to land, and a tree it
/// hit on the way down snags it. It sinks once past its sink frame, held
/// so that physics leaves it be, and the phases run at their frames.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &SlowDeathBehaviorModuleData,
) -> io::Result<u32> {
    let now = ctx.frame;
    let above_terrain = |list: &ObjectList, ctx: &NewObjectContext<'_>| -> io::Result<bool> {
        Ok(crate::ai::height_above_terrain(list, ctx, object)? > 0.0)
    };
    let state = *state_mut(list, object, module);
    if state.flags & FLUNG_INTO_AIR != 0 && state.flags & BOUNCED == 0 {
        let state = state_mut(list, object, module);
        state.sink_frame += 1;
        state.midpoint_frame += 1;
        state.destruction_frame += 1;
        if !above_terrain(list, ctx)? {
            let o = &mut list.objects[object];
            o.module_conditions = (o.module_conditions
                & !crate::art::condition_bit("EXPLODED_FLAILING"))
                | crate::art::condition_bit("EXPLODED_BOUNCING");
            state_mut(list, object, module).flags |= BOUNCED;
        }
        let tree = physics_module(list, ctx, object)
            .and_then(|p| match &list.objects[object].modules[p].state {
                ModuleState::Physics(p) => list.find(p.last_collidee),
                _ => None,
            })
            .filter(|&t| kind_of!(&ctx.things.templates[list.objects[t].template], "SHRUBBERY"));
        if tree.is_some() {
            set_disabled(list, object, DISABLED_HELD, ctx);
            // Snagged in a tree, he looks like he is parachuting
            // (`ea-SlowDeathBehavior.cpp:438-441`).
            let o = &mut list.objects[object];
            o.module_conditions = (o.module_conditions
                & !(crate::art::condition_bit("EXPLODED_FLAILING")
                    | crate::art::condition_bit("EXPLODED_BOUNCING")))
                | crate::art::condition_bit("PARACHUTING");
            let mut pos = list.objects[object].position;
            pos[2] -= d.sink_rate * 50.0;
            set_position(list, ctx, object, pos)?;
            if !above_terrain(list, ctx)? {
                destroy_object(list, ctx, object)?;
            }
        }
    }
    let state = *state_mut(list, object, module);
    if now >= state.sink_frame && d.sink_rate > 0.0 {
        set_disabled(list, object, DISABLED_HELD, ctx);
        let mut pos = list.objects[object].position;
        pos[2] -= d.sink_rate;
        set_position(list, ctx, object, pos)?;
    }
    if now >= state.midpoint_frame && state.flags & MIDPOINT_EXECUTED == 0 {
        do_phase_stuff(list, ctx, object, d, PHASE_MIDPOINT)?;
        state_mut(list, object, module).flags |= MIDPOINT_EXECUTED;
    }
    if now >= state.destruction_frame {
        do_phase_stuff(list, ctx, object, d, PHASE_FINAL)?;
        destroy_object(list, ctx, object)?;
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `onDie`: unless another slow death's AI has already handled it, the AI
/// is marked dead, and the applicable slow deaths are rolled among by their
/// probabilities. (Without an AI, each of them rolls in turn.)
pub(crate) fn on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    d: &SlowDeathBehaviorModuleData,
    info: &DamageInfo,
    out: DamageOut,
) -> io::Result<()> {
    if !is_die_applicable(list, object, &d.die_mux, info) {
        return Ok(());
    }
    if let Some(ai) = crate::pathfind::ai_module(list, object) {
        if crate::ai::ai(list, object, ai).is_ai_dead {
            return Ok(());
        }
        crate::ai::mark_as_dead(list, ctx, object, ai);
    }
    // `SlowDeathBehavior::onDie` deselects the dying object for every
    // player before it rolls among the applicable slow deaths
    // (`reference/ea-SlowDeathBehavior.cpp:497`).
    crate::dispatch::selection::deselect_object_from_all_players(list, ctx, object);
    begin_by_roll(list, ctx, object, info, out)
}

/// `JetSlowDeathBehavior::onDie`: a jet not significantly above the
/// terrain (or held at deck height) runs only its ground-death OCL and is
/// destroyed at once; otherwise the base slow death's roll begins the
/// crash. Either way the deck-height offset is cleared.
pub(crate) fn on_die_jet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    d: &JetSlowDeathBehaviorModuleData,
    info: &DamageInfo,
    out: DamageOut,
) -> io::Result<()> {
    let deck = status_bit!("DECK_HEIGHT_OFFSET");
    let on_ground = !crate::ai::chase::is_significantly_above_terrain(list, ctx, object)
        || list.objects[object].status & deck != 0;
    let result = if on_ground {
        crate::fx_events::record_fx_obj(
            list,
            ctx,
            d.fx_on_ground_death,
            crate::fx_events::FxCause::JetGroundDeath,
            object,
            0,
        );
        crate::ocl::create(list, ctx, d.ocl_on_ground_death, object, None, 0)
            .and_then(|_| destroy_object(list, ctx, object))
    } else {
        on_die(list, ctx, object, &d.slow_death, info, out)
    };
    list.objects[object].status &= !deck;
    result
}

/// The applicable slow deaths rolled among by their probabilities, and
/// the one picked begun. Picking one of the other kinds of slow death is
/// not ported.
pub(crate) fn begin_by_roll(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    info: &DamageInfo,
    out: DamageOut,
) -> io::Result<()> {
    let candidates: Vec<(usize, i32)> = (0..list.objects[object].modules.len())
        .filter_map(|m| {
            let data = module_data(list, ctx, object, m).and_then(slow_death)?;
            is_die_applicable(list, object, &data.die_mux, info)
                .then(|| (m, probability_modifier(list, object, data, out)))
        })
        .collect();
    let total: i32 = candidates.iter().map(|c| c.1).sum();
    let mut roll = ctx.random.inclusive_i32(1, total);
    for (m, modifier) in candidates {
        roll -= modifier;
        if roll <= 0 {
            match module_data(list, ctx, object, m) {
                Some(ModuleData::SlowDeath(picked)) => {
                    return begin_slow_death(list, ctx, object, m, picked);
                }
                Some(ModuleData::HelicopterSlowDeath(picked)) => {
                    return begin_helicopter_slow_death(list, ctx, object, m, picked);
                }
                Some(ModuleData::BattleBusSlowDeath(picked)) => {
                    return begin_battle_bus_slow_death(list, ctx, object, m, picked);
                }
                Some(ModuleData::JetSlowDeath(picked)) => {
                    return begin_jet_slow_death(list, ctx, object, m, picked);
                }
                Some(ModuleData::NeutronMissileSlowDeath(picked)) => {
                    return begin_neutron_missile_slow_death(list, ctx, object, m, picked);
                }
                _ => {}
            }
            let thing = &ctx.things.templates[list.objects[object].template];
            let ModuleKind::Behavior(i) = list.objects[object].modules[m].kind else {
                unreachable!("a behavior module");
            };
            return Err(unsupported(format!(
                "{}'s beginSlowDeath is not ported",
                String::from_utf8_lossy(&thing.behavior_modules[i].name)
            )));
        }
    }
    Ok(())
}

/// `NeutronMissileSlowDeathBehavior::beginSlowDeath` is the base one: the
/// blasts count from the first update after it, and the explosion's ground
/// FX is the client's.
fn begin_neutron_missile_slow_death(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &NeutronMissileSlowDeathBehaviorModuleData,
) -> io::Result<()> {
    begin_slow_death(list, ctx, object, module, &d.slow_death)
}

/// `NeutronMissileSlowDeathBehavior::doBlast`: every object within a ring's
/// outer radius is toppled away from the missile, then takes its maximum
/// damage inside the inner radius or a linear falloff down to the minimum.
/// The scorch mark is the client's. The original's push force is commented
/// out, so it is not applied here.
fn do_neutron_blast(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    blast: &BlastInfo,
    scorch_placed: &mut bool,
) -> io::Result<()> {
    if blast.outer_radius == 0.0 {
        return Ok(());
    }
    let missile_pos = list.objects[object].position;
    let others = crate::partition::objects_in_range_of_position(
        list,
        missile_pos,
        blast.outer_radius,
        |_| Ok(true),
    )?;
    let damage_type = iron_dunes_data::armor::DAMAGE_TYPE_NAMES
        .iter()
        .position(|n| *n == "EXPLOSION")
        .expect("a damage type");
    let death_type = iron_dunes_data::armor::DEATH_NAMES
        .iter()
        .position(|n| *n == "EXPLODED")
        .expect("a death type");
    for other in others {
        let other_pos = list.objects[other].position;
        let force = [
            other_pos[0] - missile_pos[0],
            other_pos[1] - missile_pos[1],
            other_pos[2] - missile_pos[2],
        ];
        crate::topple::topple_object(
            list,
            ctx,
            other,
            force,
            blast.topple_speed,
            TOPPLE_OPTIONS_NO_BOUNCE | TOPPLE_OPTIONS_NO_FX,
        )?;
        // `forceVector.length()`, inlined: retail sums y², z², then x²
        // (`doBlast` at 0x65e6a9 in 1.04).
        let dist = (force[1] * force[1] + force[2] * force[2] + force[0] * force[0]).sqrt();
        let mut amount = if dist <= blast.inner_radius {
            blast.max_damage
        } else {
            let percent = 1.0
                - ((dist - blast.inner_radius) / (blast.outer_radius - blast.inner_radius + 0.01));
            blast.max_damage * percent
        };
        if dist > blast.inner_radius && amount < blast.min_damage {
            amount = blast.min_damage;
        }
        if amount != 0.0 {
            let info = DamageInfo {
                damage_type,
                death_type,
                source: Some(object),
                amount,
                kill: false,
                status_type: 0,
            };
            body::attempt_damage(list, ctx, other, &info)?;
            // `TheGameClient->addScorch` is the client's; remember only
            // that it has been asked for.
            *scorch_placed = true;
        }
    }
    Ok(())
}

/// `NeutronMissileSlowDeathBehavior::doScorchBlast`: every object within
/// the ring's outer radius is marked burned; removing a tree's shadow is
/// the client's.
fn do_neutron_scorch_blast(
    list: &mut ObjectList,
    object: usize,
    blast: &BlastInfo,
) -> io::Result<()> {
    if blast.outer_radius == 0.0 {
        return Ok(());
    }
    let missile_pos = list.objects[object].position;
    let others = crate::partition::objects_in_range_of_position(
        list,
        missile_pos,
        blast.outer_radius,
        |_| Ok(true),
    )?;
    let burned = crate::art::condition_bit("BURNED");
    for other in others {
        list.objects[other].module_conditions |= burned;
    }
    Ok(())
}

/// `NeutronMissileSlowDeathBehavior::update`: the base's, then the frame
/// the blasts count from, and for each enabled ring its damage blast and
/// scorch blast once their delays pass (strictly after them). The ground
/// FX, scorch mark and shadow removal are the client's.
pub(crate) fn update_neutron_missile(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &NeutronMissileSlowDeathBehaviorModuleData,
) -> io::Result<u32> {
    update(list, ctx, object, module, &d.slow_death)?;
    let state = *state_mut(list, object, module);
    if state.flags & SLOW_DEATH_ACTIVATED == 0 {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let now = ctx.frame;
    let mut neutron = state.neutron_missile;
    if neutron.activation_frame == 0 {
        neutron.activation_frame = now;
        // `FXList::doFXPos(m_fxList, &pos)` on the ground below the
        // missile.
        let [x, y, _] = list.objects[object].position;
        let ground = crate::terrain::ground_height(ctx.terrain, x, y);
        crate::fx_events::record_fx_pos(
            list,
            d.fx_list,
            crate::fx_events::FxCause::NeutronMissileActivation,
            [x, y, ground],
            0.0,
            0,
        );
    }
    let since_activation = now.wrapping_sub(neutron.activation_frame);
    for (index, blast) in d.blast_info.iter().enumerate() {
        if !blast.enabled {
            continue;
        }
        if !neutron.completed_blasts[index] && since_activation as f32 > blast.delay {
            do_neutron_blast(list, ctx, object, blast, &mut neutron.scorch_placed)?;
            neutron.completed_blasts[index] = true;
        }
        if !neutron.completed_scorch_blasts[index] && since_activation as f32 > blast.scorch_delay {
            do_neutron_scorch_blast(list, object, blast)?;
            neutron.completed_scorch_blasts[index] = true;
        }
    }
    state_mut(list, object, module).neutron_missile = neutron;
    Ok(UPDATE_SLEEP_NONE)
}

/// `HelicopterSlowDeathBehavior::beginSlowDeath`: the base's, then a
/// frame for the blade to fly off, a spiral to the left from where it
/// faces at the forward speed, spinning at the least; its locomotor lifts
/// less than gravity and brakes no more than allowed. Its `SoundDeathLoop`
/// is noted for the client; the attached smoke is the client's.
fn begin_helicopter_slow_death(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &HelicopterSlowDeathBehaviorModuleData,
) -> io::Result<()> {
    begin_slow_death(list, ctx, object, module, &d.slow_death)?;
    if !d.death_sound.is_empty() {
        let id = list.objects[object].id;
        list.fx_events
            .push(crate::fx_events::FxEvent::HeldSoundStart {
                holder: id,
                slot: crate::fx_events::HeldSound::HelicopterDeathLoop,
                event: d.death_sound.clone(),
                object: id,
                unless_playing: false,
            });
    }
    let blade = ctx
        .random
        .real_f32(d.min_blade_fly_off_delay, d.max_blade_fly_off_delay) as u32;
    let forward_angle = list.objects[object].orientation;
    let h = &mut state_mut(list, object, module).helicopter;
    h.blade_fly_off_frame = blade;
    h.orbit_direction = ORBIT_DIRECTION_LEFT;
    h.forward_angle = forward_angle;
    h.forward_speed = d.spiral_orbit_forward_speed;
    h.self_spin = d.min_self_spin;
    h.self_spin_towards_max = true;
    let Some(ai) = crate::pathfind::ai_module(list, object) else {
        return Ok(());
    };
    let lift = -ctx.minefield.gravity * (1.0 - d.fall_how_fast);
    let state = crate::ai::ai_mut(list, object, ai);
    if let Some(current) = state.current_locomotor {
        let locomotor = &mut state.locomotor_set.locomotors[current];
        locomotor.max_lift = lift;
        locomotor.max_braking = d.max_braking;
    }
    Ok(())
}

/// The helicopter's push along its spiral, `Cos(m_forwardAngle) *
/// m_forwardSpeed` and `Sin(m_forwardAngle) * m_forwardSpeed`. `Cos` and
/// `Sin` are `fld; fcos; ret` and `fld; fsin; ret` (`0x8c89d0`,
/// `0x8c89c0` in the rng build), and the caller multiplies each result by
/// `m_forwardSpeed` on the stack before storing it (`0x65bef7`-`0x65bf21`),
/// so the product takes the unrounded extended sine and cosine.
fn spiral_force(forward_angle: f32, forward_speed: f32) -> [f32; 3] {
    let (sin, cos) = iron_dunes_core::fast_math::x87_sin_cos_ext(forward_angle);
    [
        iron_dunes_core::fast_math::x87_mul_ext(forward_speed, cos),
        iron_dunes_core::fast_math::x87_mul_ext(forward_speed, sin),
        0.0,
    ]
}

/// `HelicopterSlowDeathBehavior::update`: the base's; then, until it hits
/// the ground, it spins about itself (the spin ping-ponging between its
/// least and most), is pushed along its spiral, and in time throws its
/// blade (and a veteran's pilot). Once on the ground of its highest layer
/// (or in a tree) it is held; a while later it blows up into its rubble.
/// Its lists and the end of its death sound are noted for the client;
/// the effects are the client's.
pub(crate) fn update_helicopter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &HelicopterSlowDeathBehaviorModuleData,
) -> io::Result<u32> {
    update(list, ctx, object, module, &d.slow_death)?;
    let state = *state_mut(list, object, module);
    if state.flags & SLOW_DEATH_ACTIVATED == 0 {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let now = ctx.frame;
    let mut h = state.helicopter;
    if h.hit_ground_frame == 0 {
        let mut transform = crate::art::object_transform(list, object);
        transform.pre_rotate_z(h.self_spin * h.orbit_direction as f32);
        crate::object::set_transform_matrix(list, ctx, object, &transform)?;
        if d.self_spin_update_delay != 0.0
            && now.wrapping_sub(h.last_self_spin_update_frame) as f32 > d.self_spin_update_delay
        {
            if h.self_spin_towards_max {
                // Retail multiplies by the rounded reciprocal `1.0f/30`
                // instead of dividing (0x65dd6f-0x65dd75).
                h.self_spin += d.self_spin_update_amount * (1.0 / 30.0);
                if h.self_spin > d.max_self_spin {
                    h.self_spin = d.max_self_spin;
                    h.self_spin_towards_max = false;
                }
            } else {
                h.self_spin -= d.self_spin_update_amount * (1.0 / 30.0);
                if h.self_spin < d.min_self_spin {
                    h.self_spin = d.min_self_spin;
                    h.self_spin_towards_max = true;
                }
            }
            h.last_self_spin_update_frame = now;
        }
        let force = spiral_force(h.forward_angle, h.forward_speed);
        crate::physics::apply_motive_force_of(list, ctx, object, force);
        h.forward_angle += d.spiral_orbit_turn_rate * h.orbit_direction as f32;
        h.forward_speed *= d.spiral_orbit_forward_speed_damping;
        state_mut(list, object, module).helicopter = h;
        if h.blade_fly_off_frame > 0 {
            h.blade_fly_off_frame -= 1;
            state_mut(list, object, module).helicopter = h;
            if h.blade_fly_off_frame == 0 {
                // The bone through the drawable's transform; without the
                // bone, its position is taken as the bone's.
                let bones =
                    crate::art::pristine_bone_transforms(list, ctx, object, &d.blade_bone, 0, 1)?;
                let blade = bones
                    .first()
                    .map_or(list.objects[object].position, |b| b.translation());
                let blade =
                    crate::art::object_transform(list, object).bone_pos_to_world_retail(blade);
                let cause = crate::fx_events::FxCause::HelicopterSlowDeath;
                crate::fx_events::record_fx_pos(list, d.fx_blade, cause, blade, 0.0, 0);
                crate::ocl::create_at(list, ctx, d.ocl_blade, object, blade, None, None)?;
                if d.ocl_eject_pilot.is_some() && list.objects[object].veterancy_level > 0 {
                    crate::death::eject_pilot(list, ctx, d.ocl_eject_pilot, object, None)?;
                }
            }
        }
    }
    let tree = h.hit_ground_frame == 0
        && physics_module(list, ctx, object)
            .and_then(|p| match &list.objects[object].modules[p].state {
                ModuleState::Physics(p) => list.find(p.last_collidee),
                _ => None,
            })
            .is_some_and(|t| {
                kind_of!(&ctx.things.templates[list.objects[t].template], "SHRUBBERY")
            });
    if h.hit_ground_frame == 0 {
        let [x, y, z] = list.objects[object].position;
        let layer = crate::ai::highest_layer_for_destination(list, ctx, [x, y, 99999.0])?;
        crate::object::set_layer(list, ctx, object, layer)?;
        let ground = crate::ai::layer_height(list, ctx, x, y, layer)?;
        if z <= ground + 1.0 || tree {
            h.hit_ground_frame = now;
            state_mut(list, object, module).helicopter = h;
            helicopter_fx(list, ctx, d.fx_hit_ground, object);
            crate::ocl::create(list, ctx, d.ocl_hit_ground, object, None, 0)?;
            set_disabled(list, object, DISABLED_HELD, ctx);
            list.objects[object].module_conditions |= crate::art::condition_bit("SPECIAL_DAMAGED");
            let id = list.objects[object].id;
            list.fx_events
                .push(crate::fx_events::FxEvent::HeldSoundStop {
                    holder: id,
                    slot: crate::fx_events::HeldSound::HelicopterDeathLoop,
                });
        }
    }
    if h.hit_ground_frame != 0
        && now.wrapping_sub(h.hit_ground_frame) as f32 > d.delay_from_ground_to_final_death
    {
        helicopter_fx(list, ctx, d.fx_final_blow_up, object);
        crate::ocl::create(list, ctx, d.ocl_final_blow_up, object, None, 0)?;
        let Some(template) = ctx.things.find_index(&d.final_rubble_object) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "no FinalRubbleObject {}",
                    String::from_utf8_lossy(&d.final_rubble_object)
                ),
            ));
        };
        let team = list.objects[object].team;
        let rubble = crate::object::new_object(list, ctx, template, Some(team), 0)?;
        let transform = crate::art::object_transform(list, object);
        crate::object::set_transform_matrix(list, ctx, rubble, &transform)?;
        destroy_object(list, ctx, object)?;
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `setRollRate`: the physics' roll, and the flag that keeps it turning.
fn set_roll_rate(list: &mut ObjectList, object: usize, physics: usize, roll: f32) {
    let ModuleState::Physics(p) = &mut list.objects[object].modules[physics].state else {
        unreachable!("a physics module");
    };
    p.roll_rate = roll;
    crate::physics::set_has_pitch_roll_yaw(p);
}

/// `setPitchRate`: the physics' pitch, and the flag that keeps it turning.
fn set_pitch_rate(list: &mut ObjectList, object: usize, physics: usize, pitch: f32) {
    let ModuleState::Physics(p) = &mut list.objects[object].modules[physics].state else {
        unreachable!("a physics module");
    };
    p.pitch_rate = pitch;
    crate::physics::set_has_pitch_roll_yaw(p);
}

/// `JetSlowDeathBehavior::beginSlowDeath`: the base's; the frame the
/// secondary OCL counts from is recorded, the initial OCL runs, the roll
/// starts at its data rate, and the locomotor lifts less than gravity and
/// stops turning. The initial list and the death loop sound are noted for
/// the client.
fn begin_jet_slow_death(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &JetSlowDeathBehaviorModuleData,
) -> io::Result<()> {
    begin_slow_death(list, ctx, object, module, &d.slow_death)?;
    let now = ctx.frame;
    state_mut(list, object, module).jet.timer_death_frame = now;
    jet_fx(list, ctx, d.fx_initial_death, object);
    crate::ocl::create(list, ctx, d.ocl_initial_death, object, None, 0)?;
    if !d.death_loop_sound.is_empty() {
        let id = list.objects[object].id;
        list.fx_events
            .push(crate::fx_events::FxEvent::HeldSoundStart {
                holder: id,
                slot: crate::fx_events::HeldSound::JetDeathLoop,
                event: d.death_loop_sound.clone(),
                object: id,
                unless_playing: false,
            });
    }
    state_mut(list, object, module).jet.roll_rate = d.roll_rate;
    let Some(ai) = crate::pathfind::ai_module(list, object) else {
        return Ok(());
    };
    let lift = -ctx.minefield.gravity * (1.0 - d.fall_how_fast);
    let state = crate::ai::ai_mut(list, object, ai);
    if let Some(current) = state.current_locomotor {
        let locomotor = &mut state.locomotor_set.locomotors[current];
        locomotor.max_lift = lift;
        locomotor.max_turn_rate = 0.0;
    }
    Ok(())
}

/// `JetSlowDeathBehavior::update`: the base's; then it rolls (the rate
/// multiplied each frame), and while in the air finds its layer and the
/// height above it (a bridge's slop folded to the ground), crashing into
/// the hit-ground OCL once on the ground or in a tree and starting its
/// pitch. The secondary OCL runs once after its delay from death; once on
/// the ground, the final-blow-up OCL runs after its delay and the jet is
/// destroyed. The effects and audio are the client's.
pub(crate) fn update_jet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &JetSlowDeathBehaviorModuleData,
) -> io::Result<u32> {
    update(list, ctx, object, module, &d.slow_death)?;
    let state = *state_mut(list, object, module);
    if state.flags & SLOW_DEATH_ACTIVATED == 0 {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let now = ctx.frame;
    let mut jet = state.jet;
    if let Some(physics) = physics_module(list, ctx, object) {
        set_roll_rate(list, object, physics, jet.roll_rate);
    }
    jet.roll_rate *= d.roll_rate_delta;
    if jet.timer_on_ground_frame == 0 {
        let pos = list.objects[object].position;
        let layer = layer_for_destination(list, ctx, pos)?;
        crate::object::set_layer(list, ctx, object, layer)?;
        let height = if layer == LAYER_GROUND {
            // `getHeightAboveTerrain`: the cached height, which a layer
            // change keeps.
            crate::ai::height_above_terrain(list, ctx, object)?
        } else {
            let layer_height = crate::ai::layer_height(list, ctx, pos[0], pos[1], layer)?;
            let height = pos[2] - layer_height;
            // Slop a little for bridges: a jet tends to end up fractionally
            // above one.
            if (0.0..=1.0).contains(&height) {
                0.0
            } else {
                height
            }
        };
        let tree = physics_module(list, ctx, object)
            .and_then(|p| match &list.objects[object].modules[p].state {
                ModuleState::Physics(p) => list.find(p.last_collidee),
                _ => None,
            })
            .is_some_and(|t| {
                kind_of!(&ctx.things.templates[list.objects[t].template], "SHRUBBERY")
            });
        if height <= 0.0 || tree {
            let id = list.objects[object].id;
            list.fx_events
                .push(crate::fx_events::FxEvent::HeldSoundStop {
                    holder: id,
                    slot: crate::fx_events::HeldSound::JetDeathLoop,
                });
            jet_fx(list, ctx, d.fx_hit_ground, object);
            crate::ocl::create(list, ctx, d.ocl_hit_ground, object, None, 0)?;
            jet.timer_on_ground_frame = now;
            if let Some(physics) = physics_module(list, ctx, object) {
                set_pitch_rate(list, object, physics, d.pitch_rate);
            }
        }
        if jet.timer_death_frame != 0
            && now.wrapping_sub(jet.timer_death_frame) >= d.delay_secondary_from_initial_death
        {
            jet_fx(list, ctx, d.fx_secondary, object);
            crate::ocl::create(list, ctx, d.ocl_secondary, object, None, 0)?;
            jet.timer_death_frame = 0;
        }
    } else if now.wrapping_sub(jet.timer_on_ground_frame) >= d.delay_final_blow_up_from_hit_ground {
        jet_fx(list, ctx, d.fx_final_blow_up, object);
        crate::ocl::create(list, ctx, d.ocl_final_blow_up, object, None, 0)?;
        destroy_object(list, ctx, object)?;
    }
    state_mut(list, object, module).jet = jet;
    Ok(UPDATE_SLEEP_NONE)
}

/// A `JetSlowDeathBehavior` list's `doFXObj`, noted for its sounds (the
/// client draws it from the slow death's state).
fn jet_fx(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    fx: Option<iron_dunes_core::name_key::NameKey>,
    object: usize,
) {
    let cause = crate::fx_events::FxCause::JetSlowDeath;
    crate::fx_events::record_fx_obj(list, ctx, fx, cause, object, 0);
}

/// A `HelicopterSlowDeathBehavior` list's `doFXObj`, noted for its
/// sounds (the client draws it from the slow death's state).
fn helicopter_fx(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    fx: Option<iron_dunes_core::name_key::NameKey>,
    object: usize,
) {
    let cause = crate::fx_events::FxCause::HelicopterSlowDeath;
    crate::fx_events::record_fx_obj(list, ctx, fx, cause, object, 0);
}

/// `GROUND_CHECK_DELAY` and `EMPTY_HULK_CHECK_DELAY`.
const GROUND_CHECK_DELAY: u32 = 10;
const EMPTY_HULK_CHECK_DELAY: u32 = 15;

/// `BattleBusSlowDeathBehavior::onDie`: a real death, no longer the first,
/// then the base's.
pub(crate) fn on_die_battle_bus(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &BattleBusSlowDeathBehaviorModuleData,
    info: &DamageInfo,
    out: DamageOut,
) -> io::Result<()> {
    let bus = &mut state_mut(list, object, module).battle_bus;
    bus.is_real_death = true;
    bus.is_in_first_death = false;
    on_die(list, ctx, object, &d.slow_death, info, out)
}

/// `BattleBusSlowDeathBehavior::beginSlowDeath`: a real death is the
/// base's. Otherwise (its undead body's first death) it starts its first
/// death: its start list runs, it idles, stops and is thrown up and
/// spun, and its riders are hurt; it wakes at once. The effects are the
/// client's.
fn begin_battle_bus_slow_death(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &BattleBusSlowDeathBehaviorModuleData,
) -> io::Result<()> {
    if state_mut(list, object, module).battle_bus.is_real_death {
        return begin_slow_death(list, ctx, object, module, &d.slow_death);
    }
    let bus = &mut state_mut(list, object, module).battle_bus;
    bus.is_in_first_death = true;
    bus.ground_check_frame = ctx.frame + GROUND_CHECK_DELAY;
    crate::ocl::create(list, ctx, d.ocl_start_undeath, object, None, 0)?;
    if crate::pathfind::ai_module(list, object).is_some() {
        crate::ai_player::ai_idle(list, ctx, object)?;
    }
    if let Some(physics) = physics_module(list, ctx, object) {
        stop_physically(list, object, physics);
        // applyShock, then applyRandomRotation.
        let Some(ModuleData::PhysicsBehavior(pd)) = module_data(list, ctx, object, physics) else {
            unreachable!("a physics module");
        };
        let (resistance, yaw, pitch, roll) = (
            pd.shock_resistance,
            pd.shock_max_yaw,
            pd.shock_max_pitch,
            pd.shock_max_roll,
        );
        let scale = 1.0 - resistance.clamp(0.0, 1.0);
        apply_force(
            list,
            ctx,
            object,
            physics,
            [0.0, 0.0, d.throw_force * scale],
        );
        let ModuleState::Physics(p) = &list.objects[object].modules[physics].state else {
            unreachable!("a physics module");
        };
        if p.flags & crate::physics::STICK_TO_GROUND == 0 {
            // `PhysicsBehavior::applyRandomRotation` calls
            // `GameLogicRandomValue(-1.0f, 1.0f)`, whose macro resolves to
            // the integer entry point: each modifier is -1, 0 or 1.
            let modifiers = [
                ctx.random.inclusive_i32(-1, 1) as f32,
                ctx.random.inclusive_i32(-1, 1) as f32,
                ctx.random.inclusive_i32(-1, 1) as f32,
            ];
            let ModuleState::Physics(p) = &mut list.objects[object].modules[physics].state else {
                unreachable!("a physics module");
            };
            p.flags |= ALLOW_BOUNCE;
            p.yaw_rate += yaw * modifiers[0];
            p.pitch_rate += pitch * modifiers[1];
            p.roll_rate += roll * modifiers[2];
            wake_module(list, ctx, object, physics, UPDATE_SLEEP_NONE);
        }
    }
    crate::contain::process_damage_to_contained_of(
        list,
        ctx,
        object,
        d.percent_damage_to_passengers,
    )?;
    wake_module(list, ctx, object, module, UPDATE_SLEEP_NONE);
    Ok(())
}

/// `clearAcceleration` and `scrubVelocity2D(0)`.
fn stop_physically(list: &mut ObjectList, object: usize, physics: usize) {
    let ModuleState::Physics(p) = &mut list.objects[object].modules[physics].state else {
        unreachable!("a physics module");
    };
    p.accel = [0.0; 3];
    crate::ai::locomotion::scrub_velocity_2d(p, 0.0);
}

/// `BattleBusSlowDeathBehavior::update`: in its first death, once past
/// its ground check and on the ground, it lands: its landing list runs,
/// it idles, stops and is held, sleeping for good unless it must watch for
/// emptiness. A real death is the base's. Otherwise, a container left
/// empty is killed (a penalty, `EXTRA_4`) once its delay passes without
/// riders, checking every half second.
pub(crate) fn update_battle_bus(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &BattleBusSlowDeathBehaviorModuleData,
) -> io::Result<u32> {
    let bus = state_mut(list, object, module).battle_bus;
    let now = ctx.frame;
    if bus.is_in_first_death {
        let [x, y, z] = list.objects[object].position;
        let layer = list.objects[object].layer;
        let above = z - crate::ai::layer_height(list, ctx, x, y, layer)? > 0.0;
        if bus.ground_check_frame < now && !above {
            state_mut(list, object, module).battle_bus.is_in_first_death = false;
            crate::ocl::create(list, ctx, d.ocl_hit_ground, object, None, 0)?;
            list.objects[object].module_conditions |= crate::art::condition_bit("SECOND_LIFE");
            if crate::pathfind::ai_module(list, object).is_some() {
                crate::ai_player::ai_idle(list, ctx, object)?;
            }
            if let Some(physics) = physics_module(list, ctx, object) {
                stop_physically(list, object, physics);
            }
            set_disabled(list, object, DISABLED_HELD, ctx);
            return Ok(if d.empty_hulk_destruction_delay == 0 {
                crate::update::UPDATE_SLEEP_FOREVER
            } else {
                UPDATE_SLEEP_NONE
            });
        }
        return Ok(UPDATE_SLEEP_NONE);
    }
    if bus.is_real_death {
        return update(list, ctx, object, module, &d.slow_death);
    }
    if crate::contain::contain_module_data(list, ctx, object).is_none() {
        return Ok(crate::update::UPDATE_SLEEP_FOREVER);
    }
    let count = crate::contain::contain_count(list, ctx, object);
    if bus.penalty_death_frame != 0 {
        if count > 0 {
            state_mut(list, object, module)
                .battle_bus
                .penalty_death_frame = 0;
            return Ok(EMPTY_HULK_CHECK_DELAY);
        }
        if now > bus.penalty_death_frame {
            let info = DamageInfo {
                damage_type: iron_dunes_data::armor::DAMAGE_TYPE_NAMES
                    .iter()
                    .position(|n| *n == "PENALTY")
                    .expect("a damage type"),
                death_type: iron_dunes_data::armor::DEATH_NAMES
                    .iter()
                    .position(|n| *n == "EXTRA_4")
                    .expect("a death type"),
                source: None,
                amount: body::max_health(&list.objects[object]),
                kill: true,
                status_type: 0,
            };
            body::attempt_damage(list, ctx, object, &info)?;
            return Ok(crate::update::UPDATE_SLEEP_FOREVER);
        }
        return Ok(EMPTY_HULK_CHECK_DELAY);
    }
    if count == 0 {
        state_mut(list, object, module)
            .battle_bus
            .penalty_death_frame = now + d.empty_hulk_destruction_delay;
    }
    Ok(EMPTY_HULK_CHECK_DELAY)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Golden's frame-1624 GenericDebris death: the object has no maximum
    /// health, and `WWMath::Div_Safe` makes the overkill percentage zero
    /// instead of NaN, so the default modifier of 10 is used.
    #[test]
    fn zero_max_health_keeps_the_default_probability() {
        assert_eq!(div_safe(0.0, 0.0), 0.0);
        assert_eq!(div_safe(0.0, -1.0), 0.0);
        assert_eq!(div_safe(2.0, 0.0), 20_000.0);
        assert_eq!(modified_probability(10, 0, 0.0, 0.0), 10);
        assert_eq!(modified_probability(1, 0, 0.0, 0.0), 1);
        assert_eq!(modified_probability(10, 200, 100.0, 1.0), 12);
    }

    /// 05-01-50: Comanche 1291's spiral push at frames 11234 and 11235.
    /// `Cos` and `Sin` leave the extended value on the stack and the push
    /// multiplies it by the speed there; rounding the cosine and sine to
    /// `Real` first gives `C0E6954F` and `4108E729`, which move the falling
    /// helicopter one ulp off retail's x at frame 11380.
    #[test]
    fn a_helicopter_spiral_push_multiplies_the_extended_sine_and_cosine() {
        let force = spiral_force(f32::from_bits(0x400F_248A), f32::from_bits(0x413A_A5E3));
        assert_eq!(force[0].to_bits(), 0xC0E6_954E);
        assert_eq!(force[1].to_bits(), 0x4112_C882);
        let force = spiral_force(f32::from_bits(0x4014_5AFF), f32::from_bits(0x413A_A11C));
        assert_eq!(force[0].to_bits(), 0xC0FD_AD7B);
        assert_eq!(force[1].to_bits(), 0x4108_E728);
        assert_eq!(force[2], 0.0);
    }

    #[test]
    fn a_flung_death_flails_then_bounces() {
        let mut state = SlowDeathState {
            flags: SLOW_DEATH_ACTIVATED,
            ..SlowDeathState::default()
        };
        assert_eq!(exploded_condition(&state), None);
        state.flags |= FLUNG_INTO_AIR;
        assert_eq!(exploded_condition(&state), Some("EXPLODED_FLAILING"));
        state.flags |= BOUNCED;
        assert_eq!(exploded_condition(&state), Some("EXPLODED_BOUNCING"));
    }
}
