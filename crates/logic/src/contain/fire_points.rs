// Based on EA's OverlordContain.cpp, TransportContain.cpp, OpenContain.cpp,
// TunnelContain.cpp, Object.cpp and Thing.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Riders placed at a container's fire points: `OpenContain::redeployOccupants`
//! and `putObjAtNextFirePoint` (OpenContain.cpp).

use super::*;

/// `WeaponTemplate::isContactWeapon` (`RATIONALIZE_ATTACK_RANGE`): its
/// range, less a quarter cell, is under a cell.
pub(crate) fn is_contact_weapon(weapon: &WeaponTemplate) -> bool {
    weapon.attack_range - PATHFIND_CELL_SIZE_F * 0.25 < PATHFIND_CELL_SIZE_F
}

/// `Weapon::isDamageWeapon`: deploying and disarming count, hacking does
/// not, and others by their damage.
pub(crate) fn is_damage_weapon(weapon: &WeaponTemplate) -> bool {
    match DAMAGE_TYPE_NAMES[weapon.damage_type] {
        "DEPLOY" | "DISARM" => true,
        "HACK" => false,
        _ => weapon.primary_damage > 0.0 || weapon.secondary_damage > 0.0,
    }
}

/// `MAX_FIRE_POINTS`.
pub(super) const MAX_FIRE_POINTS: usize = 32;

/// `OpenContain::containReactToTransformChange` and `redeployOccupants`:
/// the fire points are looked up again (`getMultiLogicalBonePosition`,
/// the art's `FIREPOINT01` onward through the transform), then each
/// rider, the last in first, goes to the next one in turn
/// (`putObjAtNextFirePoint`): set to its position if the container
/// encloses it, otherwise to its whole transform. With `PassengersInTurret`
/// each rider instead goes to that `FIREPOINTnn` bone turned by the
/// turret's logic angle (`getSingleLogicalBonePositionOnTurret`). Without
/// fire points, or when the turret bone is unavailable, a rider goes to
/// the container's position.
pub(crate) fn redeploy_occupants(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> io::Result<()> {
    // GarrisonContain::redeployOccupants replaces OpenContain's.
    if let Some((module, d)) = garrison_module(list, ctx, container) {
        return redeploy_garrison(list, ctx, container, module, d);
    }
    // A HealContain keeps OpenContain's: its riders, the last in first,
    // each at the next fire point (without any, the pad's position).
    if let Some((module, d)) = heal_module(list, ctx, container) {
        let riders = heal_riders(list, container);
        if riders.is_empty() {
            return Ok(());
        }
        let in_turret = d.open.passengers_in_turret;
        return put_at_fire_points(list, ctx, container, module, &riders, in_turret);
    }
    let Some((module, data)) = (0..list.objects[container].modules.len()).find_map(|m| {
        match module_data(list, ctx, container, m) {
            Some(ModuleData::OverlordContain(d)) => Some((m, &d.transport.open)),
            Some(ModuleData::TransportContain(d)) => Some((m, &d.open)),
            Some(ModuleData::RiderChangeContain(d)) => Some((m, &d.transport.open)),
            Some(ModuleData::InternetHackContain(d)) => Some((m, &d.transport.open)),
            Some(ModuleData::HelixContain(d)) => Some((m, &d.transport.open)),
            _ => None,
        }
    }) else {
        return Ok(());
    };
    let riders = overlord(list, container, module).contained.clone();
    if riders.is_empty() {
        return Ok(());
    }
    // HelixContain::redeployOccupants: each rider, first in first, goes
    // 8 above the container's position.
    if let Some(ModuleData::HelixContain(_)) = module_data(list, ctx, container, module) {
        let mut pos = list.objects[container].position;
        pos[2] += 8.0;
        for &rider in &riders {
            set_position(list, ctx, rider, pos)?;
        }
        return Ok(());
    }
    put_at_fire_points(
        list,
        ctx,
        container,
        module,
        &riders,
        data.passengers_in_turret,
    )
}

/// `OpenContain::redeployOccupants`' walk over the riders, the last in
/// first, each through `putObjAtNextFirePoint`.
pub(crate) fn put_at_fire_points(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    riders: &[usize],
    passengers_in_turret: bool,
) -> io::Result<()> {
    // `m_firePointSize`: the number of `FIREPOINTnn` bones, which the
    // turret branch still wraps its own names by.
    let bones = pristine_bone_transforms(list, ctx, container, b"FIREPOINT", 1, MAX_FIRE_POINTS)?;
    if bones.is_empty() {
        let pos = list.objects[container].position;
        for &rider in riders.iter().rev() {
            set_position(list, ctx, rider, pos)?;
        }
        return Ok(());
    }
    if passengers_in_turret {
        let mut next = 0;
        for &rider in riders.iter().rev() {
            let name = format!("FIREPOINT{:02}", next + 1).into_bytes();
            let enclosing = is_enclosing_container_for(list, container, module, rider);
            match single_logical_bone_position_on_turret(list, ctx, container, 0, &name)? {
                Some(m) if enclosing => set_position(list, ctx, rider, m.translation())?,
                Some(m) => set_transform_matrix(list, ctx, rider, &m)?,
                None => {
                    let pos = list.objects[container].position;
                    set_position(list, ctx, rider, pos)?;
                }
            }
            next += 1;
            if next >= bones.len() {
                next = 0;
            }
        }
        return Ok(());
    }
    // `convertBonePosToWorldPos` inlines `Matrix3D::mul`'s summation order,
    // with the x87's rounding.
    let transform = object_transform(list, container);
    let fire_points: Vec<Matrix3D> = bones
        .iter()
        .map(|bone| Matrix3D::multiply_retail_x87(&transform, bone))
        .collect();
    let mut next = 0;
    for &rider in riders.iter().rev() {
        let m = fire_points[next];
        // `isEnclosingContainerFor`: an overlord's first rider and a
        // helix's portable structure take the whole transform; every
        // other container (`OpenContain`'s) encloses its riders.
        if is_enclosing_container_for(list, container, module, rider) {
            set_position(list, ctx, rider, m.translation())?;
        } else {
            set_transform_matrix(list, ctx, rider, &m)?;
        }
        next += 1;
        if next >= fire_points.len() {
            next = 0;
        }
    }
    Ok(())
}
