//! `DemoTrapUpdate`: a GLA demo trap, in proximity or manual mode by its
//! current weapon slot, detonating when an enemy comes near.

use crate::contain::relationship;
use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::OBJECT_STATUS_UNDER_CONSTRUCTION;
use crate::object::{find_weapon_template_set, NewObjectContext, ObjectList};
use crate::player::Relationship;
use crate::terrain::ground_height;
use crate::update::UPDATE_SLEEP_NONE;
use iron_dunes_data::module::DemoTrapUpdateModuleData;
use std::io;

/// `OBJECT_STATUS_SOLD`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;

/// `WEAPONSET_VETERAN`.
pub(crate) const WEAPONSET_VETERAN: u32 = 1 << 0;

/// A `DemoTrapUpdate`'s state, with the object's current weapon slot and
/// the weapon set it is in (the object's weapons are not modelled).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DemoTrap {
    pub next_scan_frames: i32,
    pub detonated: bool,
    /// The current weapon slot, an index into `WEAPON_SLOT_NAMES`.
    pub current_slot: usize,
    /// The template's weapon set the slot is in.
    pub weapon_set: Option<usize>,
}

fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message.to_owned())
}

/// `DemoTrapUpdate::onObjectCreated`: the veteran weapon set flag, which
/// changes the weapon set (releasing any lock, the current weapon back
/// to primary, unless the lock is shared across sets, as none is yet),
/// then the default mode's slot locked as current if that set has a
/// weapon there.
pub(crate) fn on_object_created(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &DemoTrapUpdateModuleData,
) {
    let o = &mut list.objects[object];
    o.weapon_set_flags |= WEAPONSET_VETERAN;
    let template = &ctx.things.templates[o.template];
    let set = find_weapon_template_set(template, o.weapon_set_flags);
    let slot = if data.defaults_to_proximity_mode {
        data.proximity_mode_weapon_slot
    } else {
        data.manual_mode_weapon_slot
    };
    let has_weapon = set.is_some_and(|s| template.weapon_sets[s].weapons[slot].is_some());
    let ModuleState::DemoTrap(trap) = &mut o.modules[module].state else {
        unreachable!("a DemoTrapUpdate");
    };
    trap.weapon_set = set;
    trap.current_slot = if has_weapon { slot } else { 0 };
}

/// `DemoTrapUpdate::update`, every frame. Detonated, being built or sold,
/// it waits; dead, it detonates if it does when killed. In the detonation
/// slot (a command's doing) it detonates. Otherwise every scan rate, in
/// proximity mode, it looks at everything within its range across the
/// ground (itself too) but the ignored kinds and the dead: an idle dozer
/// is never disarming it; a non-enemy stops the scan unless it
/// detonates with friends near, and an enemy on the ground within the
/// range detonates it. Detonating (its weapon and death) is not ported,
/// nor is a weapon set that has changed since it was made.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &DemoTrapUpdateModuleData,
) -> io::Result<u32> {
    let o = &list.objects[object];
    let ModuleState::DemoTrap(trap) = &o.modules[module].state else {
        unreachable!("a DemoTrapUpdate");
    };
    if trap.detonated {
        return Ok(UPDATE_SLEEP_NONE);
    }
    if o.status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_SOLD) != 0 {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let detonate = || Err(unsupported("detonating a demo trap is not ported"));
    if o.effectively_dead {
        if data.detonate_when_killed {
            return detonate();
        }
        return Ok(UPDATE_SLEEP_NONE);
    }
    let template = &ctx.things.templates[o.template];
    if find_weapon_template_set(template, o.weapon_set_flags) != trap.weapon_set {
        return Err(unsupported(
            "a demo trap's weapon set changing is not ported",
        ));
    }
    let slot = trap.current_slot;
    if slot == data.detonation_weapon_slot {
        return detonate();
    }
    let ModuleState::DemoTrap(trap) = &mut list.objects[object].modules[module].state else {
        unreachable!("a DemoTrapUpdate");
    };
    if trap.next_scan_frames > 0 {
        trap.next_scan_frames -= 1;
        return Ok(UPDATE_SLEEP_NONE);
    }
    if slot == data.manual_mode_weapon_slot {
        return Ok(UPDATE_SLEEP_NONE);
    }
    trap.next_scan_frames = data.scan_frames as i32;

    let [x, y, _] = list.objects[object].position;
    let range_sqr = data.trigger_detonation_range * data.trigger_detonation_range;
    let mut shall_detonate = false;
    for other in 0..list.objects.len() {
        if !list.partition.data.get(other).is_some_and(Option::is_some) {
            continue;
        }
        let them = &list.objects[other];
        let [ox, oy, oz] = them.position;
        let dist_sqr = (ox - x) * (ox - x) + (oy - y) * (oy - y);
        if dist_sqr > range_sqr {
            continue;
        }
        let thing = &ctx.things.templates[them.template];
        if thing.kind_of & data.ignore_kind_of != 0 || them.effectively_dead {
            continue;
        }
        // A dozer disarming it is attacking it, which an idle one is not.
        debug_assert!(!is_kind_of(thing, "DOZER") || them.status & (1 << 23) == 0);
        if relationship(list, ctx, object, other) != Relationship::Enemies {
            if !data.friendly_detonation {
                return Ok(UPDATE_SLEEP_NONE);
            }
            continue;
        }
        if oz - ground_height(ctx.terrain, ox, oy) > 0.0 {
            continue;
        }
        shall_detonate = true;
    }
    if shall_detonate {
        return detonate();
    }
    Ok(UPDATE_SLEEP_NONE)
}
