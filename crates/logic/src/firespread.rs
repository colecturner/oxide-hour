// Based on EA's FireSpreadUpdate.cpp and FlammableUpdate.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `FireSpreadUpdate`: while its object is aflame, it makes its embers,
//! ignites the closest flammable object that can catch fire, and sleeps a
//! random delay until the next try. The embers' particles and sounds are the
//! client's.
use crate::death::status_bit;
use crate::flammable;
use crate::object::{NewObjectContext, ObjectList};
use crate::update::UPDATE_SLEEP_FOREVER;
use crate::upgrade::module_data;
use iron_dunes_data::module::{FireSpreadUpdateModuleData, FlammableUpdateModuleData, ModuleData};
use std::io;

/// `findUpdateModule` for `FlammableUpdate`: its first module on the object
/// and its data.
fn first_flammable<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
) -> Option<(usize, &'a FlammableUpdateModuleData)> {
    (0..list.objects[object].modules.len()).find_map(|module| {
        match module_data(list, ctx, object, module) {
            Some(ModuleData::FlammableUpdate(data)) => Some((module, data)),
            _ => None,
        }
    })
}

/// `PartitionFilterFlammable::allow`: the object has a `FlammableUpdate`
/// that would ignite now.
fn would_ignite(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    first_flammable(list, ctx, object)
        .is_some_and(|(module, _)| flammable::would_ignite(list, object, module))
}

/// `calcNextSpreadDelay`: a logic random delay of at least a frame.
fn calc_next_spread_delay(
    ctx: &mut NewObjectContext<'_>,
    data: &FireSpreadUpdateModuleData,
) -> u32 {
    (ctx.random.inclusive_i32(
        data.min_spread_try_delay as i32,
        data.max_spread_try_delay as i32,
    ) as u32)
        .max(1)
}

/// `update`: not aflame, it sleeps forever; otherwise it creates its
/// embers, ignites the closest flammable object in range that can catch
/// fire (if any), and sleeps until its next try.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    _module: usize,
    data: &FireSpreadUpdateModuleData,
) -> io::Result<u32> {
    if list.objects[object].status & status_bit("AFLAME") == 0 {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    crate::ocl::create(list, ctx, data.ocl_embers, object, None, 0)?;
    if data.spread_try_range != 0.0 {
        let target = crate::partition::closest_object_center_3d(
            list,
            object,
            data.spread_try_range,
            |other| Ok(would_ignite(list, ctx, other)),
        )?;
        if let Some(target) = target {
            if let Some((module, data)) = first_flammable(list, ctx, target) {
                flammable::try_to_ignite(list, ctx, target, module, data);
            }
        }
    }
    Ok(calc_next_spread_delay(ctx, data))
}
