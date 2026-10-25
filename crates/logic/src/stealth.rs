//! `StealthUpdate`: an object that stealths once allowed and its delay
//! has passed, and is revealed while detected.

use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList};
use crate::partition::is_garrisonable;
use crate::physics::physics_module;
use crate::properties::OBJECT_STATUS_SCRIPT_UNSTEALTHED;
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::controlling_player;
use iron_dunes_data::module::StealthUpdateModuleData;
use std::io;

/// `OBJECT_STATUS_UNDER_CONSTRUCTION`, `IS_FIRING_WEAPON`, `STEALTHED`,
/// `DETECTED`, `CAN_STEALTH`, `SOLD` and `IS_USING_ABILITY`.
const OBJECT_STATUS_UNDER_CONSTRUCTION: u128 = 1 << 3;
const OBJECT_STATUS_IS_FIRING_WEAPON: u128 = 1 << 14;
const OBJECT_STATUS_STEALTHED: u128 = 1 << 16;
const OBJECT_STATUS_DETECTED: u128 = 1 << 17;
const OBJECT_STATUS_CAN_STEALTH: u128 = 1 << 18;
const OBJECT_STATUS_SOLD: u128 = 1 << 19;
const OBJECT_STATUS_IS_USING_ABILITY: u128 = 1 << 24;

/// The `STEALTH_NOT_WHILE_*` and `STEALTH_ONLY_WITH_BLACK_MARKET` levels.
const STEALTH_NOT_WHILE_ATTACKING: u32 = 0x01;
const STEALTH_NOT_WHILE_MOVING: u32 = 0x02;
const STEALTH_NOT_WHILE_USING_ABILITY: u32 = 0x04;
const STEALTH_NOT_WHILE_FIRING_WEAPON: u32 = 0x08 | 0x10 | 0x20;
const STEALTH_ONLY_WITH_BLACK_MARKET: u32 = 0x40;
const STEALTH_NOT_WHILE_RIDERS_ATTACKING: u32 = 0x100;

/// `INVALID_VEL_MAG`.
const INVALID_VEL_MAG: f32 = -1.0;

fn unsupported(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, what.to_owned())
}

/// `StealthUpdate::update`, for an object with no saved disguise to
/// restore, no disguise transition, no victim (none attacks yet) and no
/// granted frames: a disabled one sleeps forever. Its own rules apply
/// (stealth by a rider is not ported); allowed, it stealths once its
/// allowed frame comes, otherwise it waits its delay from now and
/// unstealths. Detection, which nothing marks yet, has expired, so it is
/// not detected. The drawable's opacity, pulse phase and stealth look,
/// the sounds and the hint are the client's. It runs every frame while
/// enabled.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &StealthUpdateModuleData,
) -> io::Result<u32> {
    let now = ctx.frame;
    let ModuleState::Stealth { enabled, .. } = list.objects[object].modules[module].state else {
        unreachable!("a stealth module");
    };
    if !enabled {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    let has_riders = list.objects.iter().any(|o| o.contained_by == Some(object));
    if data.use_rider_stealth && has_riders {
        return Err(unsupported("stealth by a rider is not ported"));
    }
    // A reveal distance from the target needs the AI's current victim:
    // none attacks yet.
    let allowed = allowed_to_stealth(list, ctx, object, module, data, has_riders)?;
    let o = &mut list.objects[object];
    let ModuleState::Stealth {
        stealth_allowed_frame,
        detection_expires_frame,
        ..
    } = &mut o.modules[module].state
    else {
        unreachable!("a stealth module");
    };
    if allowed {
        if *stealth_allowed_frame > now {
            return Ok(UPDATE_SLEEP_NONE);
        }
        o.status |= OBJECT_STATUS_STEALTHED;
    } else {
        *stealth_allowed_frame = now.wrapping_add(data.stealth_delay);
        o.status &= !OBJECT_STATUS_STEALTHED;
    }
    let detected = *detection_expires_frame > now;
    let was_detected = o.status & OBJECT_STATUS_DETECTED != 0;
    if detected {
        o.status |= OBJECT_STATUS_DETECTED;
    } else {
        o.status &= !OBJECT_STATUS_DETECTED;
    }
    if detected != was_detected && o.contained_by.is_some() {
        return Err(unsupported(
            "a garrison recalculating its apparent controlling player is not ported",
        ));
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `StealthUpdate::allowedToStealth`, with the object its own stealth
/// owner. The black market check, when due, draws a delay from the logic
/// random stream before looking for a living, finished, unsold black
/// market of the controlling player. No object has taken damage yet,
/// so the damage rule never applies, and none has fired, so the firing
/// rules apply only as the status does.
fn allowed_to_stealth(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &StealthUpdateModuleData,
    has_riders: bool,
) -> io::Result<bool> {
    let now = ctx.frame;
    let flags = data.stealth_level;
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    if is_kind_of(thing, "SPAWNS_ARE_THE_WEAPONS") {
        return Err(unsupported(
            "a spawner's check that its slaves are stealthed is not ported",
        ));
    }
    let status = o.status;
    if flags & STEALTH_NOT_WHILE_ATTACKING != 0 && status & OBJECT_STATUS_IS_FIRING_WEAPON != 0 {
        return Ok(false);
    }
    if flags & STEALTH_NOT_WHILE_USING_ABILITY != 0 && status & OBJECT_STATUS_IS_USING_ABILITY != 0
    {
        return Ok(false);
    }
    let ModuleState::Stealth {
        next_black_market_check_frame,
        ..
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a stealth module");
    };
    if flags & STEALTH_ONLY_WITH_BLACK_MARKET != 0 && *next_black_market_check_frame < now {
        let delay = data.black_market_check_frames as i32 + ctx.random.inclusive_i32(0, 10);
        *next_black_market_check_frame = next_black_market_check_frame.wrapping_add(delay as u32);
        let player = controlling_player(list, ctx, object);
        let black_market = (0..list.objects.len()).any(|i| {
            let other = &list.objects[i];
            is_kind_of(&ctx.things.templates[other.template], "FS_BLACK_MARKET")
                && !other.effectively_dead
                && other.status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_SOLD) == 0
                && controlling_player(list, ctx, i) == player
        });
        if !black_market {
            return Ok(false);
        }
    }
    let o = &list.objects[object];
    if status & OBJECT_STATUS_CAN_STEALTH == 0 {
        return Ok(false);
    }
    if data.required_status != 0 && status & data.required_status != data.required_status {
        return Ok(false);
    }
    if status & data.forbidden_status != 0 {
        return Ok(false);
    }
    if flags & STEALTH_NOT_WHILE_FIRING_WEAPON != 0 && status & OBJECT_STATUS_IS_FIRING_WEAPON != 0
    {
        return Err(unsupported("stealth while firing a weapon is not ported"));
    }
    if o.contained_by
        .is_some_and(|c| !is_garrisonable(list, ctx, c))
    {
        return Ok(false);
    }
    if flags & STEALTH_NOT_WHILE_RIDERS_ATTACKING != 0 && has_riders {
        return Err(unsupported(
            "stealth while riders may be attacking is not ported",
        ));
    }
    if flags & STEALTH_NOT_WHILE_MOVING != 0 {
        if let Some(p) = physics_module(list, ctx, object) {
            let ModuleState::Physics(physics) = &mut list.objects[object].modules[p].state else {
                unreachable!("a physics module");
            };
            // getVelocityMagnitude caches the magnitude.
            if physics.vel_mag == INVALID_VEL_MAG {
                let [x, y, z] = physics.vel;
                physics.vel_mag = (x * x + y * y + z * z).sqrt();
            }
            if physics.vel_mag > data.stealth_speed {
                return Ok(false);
            }
        }
    }
    let o = &list.objects[object];
    if o.script_status & OBJECT_STATUS_SCRIPT_UNSTEALTHED != 0 {
        return Ok(false);
    }
    Ok(true)
}
