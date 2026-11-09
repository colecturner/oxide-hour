// Based on EA's HordeUpdate.cpp and AIUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `HordeUpdate`: a unit counting the like units around it, joining the
//! horde (and taking its weapon bonus) when there are enough or when a
//! true horde member is close, and `AIUpdateInterface::evaluateMoraleBonus`,
//! which sets the horde, nationalism and fanaticism bonuses.

use crate::contain::relationship;
use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList};
use crate::partition::{center_distance_sqr_2d, objects_in_range, DistanceCalc};
use crate::pathfind::ai_module;
use crate::player::Relationship;
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::{controlling_player, template_mask, UpgradeMask};
use iron_dunes_data::module::{HordeUpdateModuleData, ModuleData};
use std::io;

/// `WEAPONBONUSCONDITION_HORDE`, `_NATIONALISM` and `_FANATICISM`.
const WEAPONBONUSCONDITION_HORDE: u32 = 1 << 1;
const WEAPONBONUSCONDITION_NATIONALISM: u32 = 1 << 4;
const WEAPONBONUSCONDITION_FANATICISM: u32 = 1 << 23;

/// `getHUI`: the object's first horde module, and whether it is a true
/// horde member.
fn first_horde(list: &ObjectList, object: usize) -> Option<bool> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match m.state {
            ModuleState::Horde {
                true_horde_member, ..
            } => Some(true_horde_member),
            _ => None,
        })
}

/// `PartitionFilterHordeMember::allow`: another horde unit (of the same
/// template if it must match exactly) of all the module's kinds, an ally
/// if it must be, and on the map exactly when the unit is.
fn horde_member(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
    data: &HordeUpdateModuleData,
) -> bool {
    let (us, them) = (&list.objects[object], &list.objects[other]);
    if data.exact_match && us.template != them.template {
        return false;
    }
    if first_horde(list, other).is_none() {
        return false;
    }
    if ctx.things.templates[them.template].kind_of & data.kind_of != data.kind_of {
        return false;
    }
    if data.allies_only && relationship(list, ctx, object, other) != Relationship::Allies {
        return false;
    }
    us.off_map == them.off_map
}

/// `HordeUpdate::update`. An infantry unit counts its horde every update
/// and sleeps the update rate; any other counts once the rate has passed
/// since it last did, and updates every frame (to keep its terrain
/// decal, which is the client's). Counting, the unit is a true member
/// with at least `Count` - 1 others within `Radius` of its bounding
/// sphere, and otherwise in the horde only with a true member within
/// the rub-off radius of its center; then its AI evaluates its morale.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &HordeUpdateModuleData,
) -> io::Result<u32> {
    let ModuleState::Horde {
        last_horde_refresh_frame,
        ..
    } = list.objects[object].modules[module].state
    else {
        unreachable!("a HordeUpdate");
    };
    let thing = &ctx.things.templates[list.objects[object].template];
    let infantry = is_kind_of(thing, "INFANTRY");
    if infantry || ctx.frame > last_horde_refresh_frame.wrapping_add(data.update_rate) {
        let members = objects_in_range(
            list,
            object,
            data.min_dist,
            DistanceCalc::BoundingSphere3d,
            |other| Ok(horde_member(list, ctx, object, other, data)),
        )?;
        let true_member = members.len() as i32 >= data.min_count - 1;
        let rub_off_radius_sqr = data.rub_off_radius * data.rub_off_radius;
        let in_horde = true_member
            || members.iter().any(|&other| {
                first_horde(list, other) == Some(true)
                    && center_distance_sqr_2d(list, object, other) <= rub_off_radius_sqr
            });
        let ModuleState::Horde {
            in_horde: in_horde_state,
            last_horde_refresh_frame,
            true_horde_member,
            ..
        } = &mut list.objects[object].modules[module].state
        else {
            unreachable!("a HordeUpdate");
        };
        *last_horde_refresh_frame = ctx.frame;
        *in_horde_state = in_horde;
        *true_horde_member = true_member;
        if ai_module(list, object).is_some() {
            evaluate_morale_bonus(list, ctx, object)?;
        }
    }
    Ok(if infantry {
        data.update_rate
    } else {
        UPDATE_SLEEP_NONE
    })
}

/// `AIUpdateInterface::evaluateMoraleBonus` (`ALLOW_DEMORALIZE` is not
/// defined): the horde bonus while any horde module has the unit in a
/// horde, and nationalism (with fanaticism) while its player has the
/// upgrades, unless a horde module the unit is in disallows them. Each
/// changed condition rescans the weapon set's reload timing.
pub(crate) fn evaluate_morale_bonus(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let [nationalism_upgrade, fanaticism_upgrade] =
        *list.morale_upgrades.get_or_insert_with(|| {
            [&b"Upgrade_Nationalism"[..], b"Upgrade_Fanaticism"]
                .map(|name| ctx.upgrades.find(name, ctx.name_keys).map(template_mask))
        });
    let player = controlling_player(list, ctx, object);
    let completed = ctx.players.players[player].upgrades_completed;
    let has = |upgrade: Option<UpgradeMask>| upgrade.is_some_and(|m| completed & m != 0);
    let (mut nationalism, mut fanaticism) = (has(nationalism_upgrade), has(fanaticism_upgrade));
    let o = &list.objects[object];
    let mut horde = false;
    for (m, made) in o.modules.iter().enumerate() {
        if let ModuleState::Horde { in_horde: true, .. } = made.state {
            horde = true;
            if let Some(ModuleData::HordeUpdate(d)) =
                crate::upgrade::module_data(list, ctx, object, m)
            {
                if !d.allowed_nationalism {
                    nationalism = false;
                    fanaticism = false;
                }
            }
        }
    }
    crate::weapon::set_weapon_bonus_condition(
        list,
        ctx,
        object,
        WEAPONBONUSCONDITION_HORDE,
        horde,
    )?;
    if nationalism {
        crate::weapon::set_weapon_bonus_condition(
            list,
            ctx,
            object,
            WEAPONBONUSCONDITION_NATIONALISM,
            true,
        )?;
        crate::weapon::set_weapon_bonus_condition(
            list,
            ctx,
            object,
            WEAPONBONUSCONDITION_FANATICISM,
            fanaticism,
        )?;
    } else {
        crate::weapon::set_weapon_bonus_condition(
            list,
            ctx,
            object,
            WEAPONBONUSCONDITION_NATIONALISM,
            false,
        )?;
    }
    Ok(())
}
