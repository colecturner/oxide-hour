// Based on EA's OverlordContain.cpp, TransportContain.cpp, OpenContain.cpp,
// TunnelContain.cpp, Object.cpp and Thing.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `OverlordContain`'s redirection to its rider's contain, and its
//! `onDie` and `onDelete` (OverlordContain.cpp).

use super::*;

/// `OverlordContain::getRedirectedContain`: the contain module of the first
/// rider, once a portable structure has turned the redirection on. None
/// while empty, while not redirecting, or when the first rider has no
/// contain of its own.
pub(super) fn redirected_contain(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
) -> Option<(usize, usize)> {
    let ModuleState::Overlord(contain) = &list.objects[container].modules[module].state else {
        return None;
    };
    if !contain.redirection_activated {
        return None;
    }
    let &rider = contain.contained.first()?;
    contain_module_index(list, ctx, rider).map(|rider_module| (rider, rider_module))
}

/// `OverlordContain::getRedirectedContain`, asked whether there is one.
pub(super) fn has_redirected_contain(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
) -> bool {
    redirected_contain(list, ctx, container, module).is_some()
}

/// The object's `OverlordContain` module, if it has one.
pub(super) fn overlord_module(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<usize> {
    (0..list.objects[object].modules.len()).find(|&module| {
        matches!(
            module_data(list, ctx, object, module),
            Some(ModuleData::OverlordContain(_))
        )
    })
}

/// `OverlordContain::onDie`: with a contain on its rider, the rider dies before
/// the rest, so nothing is passed on to it in the middle of that. Then the
/// transport's.
pub(crate) fn overlord_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &OverlordContainModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    if has_redirected_contain(list, ctx, container, module) {
        let contain = overlord(list, container, module);
        contain.redirection_activated = false;
        let rider = contain.contained[0];
        kill(list, ctx, rider)?;
    }
    transport_on_die(list, ctx, container, module, &d.transport, info)
}

/// `OverlordContain::onDelete`: with a contain on its rider, the rider's
/// riders come out (through the rider's `removeAllContained`, in its list
/// order), then the rider does, so the base's deletion has nobody left to
/// destroy. Without one, the base destroys its riders as a transport's are.
pub(crate) fn overlord_on_delete(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &OverlordContainModuleData,
) -> io::Result<()> {
    if !has_redirected_contain(list, ctx, container, module) {
        return Ok(());
    }
    let rider = overlord(list, container, module).contained[0];
    // `getRedirectedContain()->removeAllContained()`.
    crate::capture::remove_all_contained(list, ctx, rider, false)?;
    overlord(list, container, module).redirection_activated = false;
    while let Some(&rider) = overlord(list, container, module).contained.first() {
        remove_from_contain_via_iterator(list, ctx, container, module, rider, &d.transport)?;
    }
    Ok(())
}

/// `friend_getRider`, the literal list's first rider: what
/// `OverlordContain::isEnclosingContainerFor` asks, never a redirected one.
pub(crate) fn first_contained_own(list: &ObjectList, container: usize) -> Option<usize> {
    for module in &list.objects[container].modules {
        match &module.state {
            ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
                return contain.contained.first().copied();
            }
            ModuleState::Garrison(state) => return state.contain.contained.first().copied(),
            _ => {}
        }
    }
    list.riders_of(container)
        .into_iter()
        .min_by_key(|&rider| (list.objects[rider].contained_by_frame, rider))
}

/// `OverlordContain::getRedirectedContain`'s rider: the first rider of a
/// redirecting overlord, when that rider has a contain.
pub(crate) fn redirected_rider(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> Option<usize> {
    let module = overlord_module(list, ctx, container)?;
    redirected_contain(list, ctx, container, module).map(|(rider, _)| rider)
}
