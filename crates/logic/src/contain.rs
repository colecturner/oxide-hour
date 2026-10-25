// Based on EA's OverlordContain.cpp, TransportContain.cpp, OpenContain.cpp
// and Object.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Containers, so far `OverlordContain`'s initial payload: the objects its
//! `onObjectCreated` makes and puts inside, while the container itself is
//! still being made.
use crate::art::{object_transform, pristine_bone_transforms, Matrix3D};
use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::{new_object, set_position, set_transform_matrix, NewObjectContext, ObjectList};
use crate::player::Relationship;
use crate::properties::{set_disabled, DISABLED_HELD};
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_data::module::{ModuleData, OverlordContainModuleData, TransportContainModuleData};
use std::io;

/// `OBJECT_STATUS_UNSELECTABLE`, `OBJECT_STATUS_MASKED` and
/// `OBJECT_STATUS_STEALTHED`.
const OBJECT_STATUS_UNSELECTABLE: u128 = 1 << 4;
const OBJECT_STATUS_MASKED: u128 = 1 << 22;
const OBJECT_STATUS_STEALTHED: u128 = 1 << 16;

/// A `TransportContain`'s state, with its `OpenContain` part, and an
/// `OverlordContain`'s redirection.
#[derive(Debug, Clone, PartialEq)]
pub struct TransportContain {
    /// `m_containList`: object indices, in order.
    pub contained: Vec<usize>,
    pub stealth_units_contained: i32,
    /// `m_playerEnteredMask`: the last rider's controlling player's bit.
    pub player_entered_mask: u32,
    pub load_sounds_enabled: bool,
    pub extra_slots_in_use: i32,
    pub redirection_activated: bool,
    pub payload_created: bool,
}

impl Default for TransportContain {
    fn default() -> Self {
        Self {
            contained: Vec::new(),
            stealth_units_contained: 0,
            player_entered_mask: 0,
            load_sounds_enabled: true,
            extra_slots_in_use: 0,
            redirection_activated: false,
            payload_created: false,
        }
    }
}

fn overlord(list: &mut ObjectList, object: usize, module: usize) -> &mut TransportContain {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Overlord(contain) | ModuleState::Transport(contain) => contain,
        _ => unreachable!("a TransportContain module"),
    }
}

/// `Object::getRelationship` of one object to another (an undetected
/// defector is never one as objects are made): the controlling player's
/// relationship to the other's player, neutral when it has none. The
/// teams' own overrides come only from scripts.
pub(crate) fn relationship(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    from: usize,
    to: usize,
) -> Relationship {
    let (from, to) = (
        controlling_player(list, ctx, from),
        controlling_player(list, ctx, to),
    );
    ctx.players.players[from]
        .relations
        .get(&to)
        .copied()
        .unwrap_or(Relationship::Neutral)
}

/// `OverlordContain::createPayload`, from `onObjectCreated`: each payload
/// template that exists is made on the container's team and put inside
/// if the container can take it, with its load sounds off. A payload the
/// container cannot take stays where it was made.
pub(crate) fn create_payload(
    list: &mut ObjectList,
    container: usize,
    module: usize,
    data: &OverlordContainModuleData,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    overlord(list, container, module).load_sounds_enabled = false;
    for name in &data.payload_template_names {
        let Some(template) = ctx.things.find_index(name) else {
            continue;
        };
        let team = list.objects[container].team;
        let payload = new_object(list, ctx, template, Some(team), 0)?;
        if is_valid_container_for(list, container, module, payload, data, ctx) {
            add_to_contain(list, container, module, payload, data, ctx)?;
        }
    }
    let contain = overlord(list, container, module);
    contain.load_sounds_enabled = true;
    contain.payload_created = true;
    Ok(())
}

/// `isValidContainerFor` with the capacity checked, while the container
/// is not redirecting (it holds nothing yet): `TransportContain`'s, then
/// `OpenContain`'s. The rider must be of an allowed kind and none
/// forbidden, of a relationship the container lets in, of the same
/// controlling player, transportable, and fit in the free slots. (A
/// special zero-slot container stands for its first rider, and has none
/// as it is made.)
fn is_valid_container_for(
    list: &ObjectList,
    container: usize,
    module: usize,
    rider: usize,
    data: &OverlordContainModuleData,
    ctx: &NewObjectContext<'_>,
) -> bool {
    let open = &data.transport.open;
    let thing = &ctx.things.templates[list.objects[rider].template];
    if thing.kind_of & open.allow_inside_kind_of == 0
        || thing.kind_of & open.forbid_inside_kind_of != 0
    {
        return false;
    }
    let allowed = match relationship(list, ctx, rider, container) {
        Relationship::Allies => open.allow_allies_inside,
        Relationship::Enemies => open.allow_enemies_inside,
        Relationship::Neutral => open.allow_neutral_inside,
    };
    if !allowed {
        return false;
    }
    if controlling_player(list, ctx, rider) != controlling_player(list, ctx, container) {
        return false;
    }
    let slots = i32::from(thing.transport_slot_count);
    if slots == 0 {
        return false;
    }
    let ModuleState::Overlord(contain) = &list.objects[container].modules[module].state else {
        return false;
    };
    contain.extra_slots_in_use + contain.contained.len() as i32 + slots
        <= data.transport.slot_capacity
}

/// `OpenContain::addToContain`, while the container is not redirecting:
/// the rider joins the list (it is the first, so the container does not
/// enclose it and it stays in the world), the riders are redeployed,
/// then `onContaining` and the rider's `onContainedBy`. Not ported: a
/// booby trap (none as objects are made), the drawable's condition, and
/// the armed riders' weapon set and the combat bike's weapon timer,
/// which need weapons. The load sounds are off.
fn add_to_contain(
    list: &mut ObjectList,
    container: usize,
    module: usize,
    rider: usize,
    data: &OverlordContainModuleData,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    if list.objects[rider].contained_by.is_some() {
        return Ok(());
    }
    let thing = &ctx.things.templates[list.objects[rider].template];
    let player = controlling_player(list, ctx, rider);
    let contain = overlord(list, container, module);
    contain.contained.push(rider);
    if is_kind_of(thing, "STEALTH_GARRISON") {
        contain.stealth_units_contained += 1;
    }
    contain.player_entered_mask = 1 << player;
    redeploy_occupants(list, ctx, container)?;

    // TransportContain::onContaining: riders are held, and take their
    // extra slots.
    set_disabled(list, rider, DISABLED_HELD, ctx);
    let contain = overlord(list, container, module);
    contain.extra_slots_in_use += i32::from(thing.transport_slot_count) - 1;
    // OverlordContain::onContaining: a portable structure turns on the
    // redirection, and gives the container its experience. Stealth would
    // be granted to it by a stealthed container, which none is yet.
    if is_kind_of(thing, "PORTABLE_STRUCTURE") {
        contain.redirection_activated = true;
        if data.experience_sink_for_rider {
            list.objects[rider].experience_sink = list.objects[container].id;
        }
        debug_assert_eq!(list.objects[container].status & OBJECT_STATUS_STEALTHED, 0);
    }

    // Object::onContainedBy: unselectable, and masked only if enclosed,
    // which the first rider of an overlord is not. The partition's
    // update is not ported.
    let frame = ctx.frame;
    let object = &mut list.objects[rider];
    object.status |= OBJECT_STATUS_UNSELECTABLE;
    object.status &= !OBJECT_STATUS_MASKED;
    object.contained_by = Some(container);
    object.contained_by_frame = frame;
    Ok(())
}

/// `MAX_FIRE_POINTS`.
const MAX_FIRE_POINTS: usize = 32;

/// `OpenContain::containReactToTransformChange` and `redeployOccupants`:
/// the fire points are looked up again (`getMultiLogicalBonePosition`,
/// the art's `FIREPOINT01` onward through the transform), then each
/// rider, the last in first, goes to the next one in turn
/// (`putObjAtNextFirePoint`): set to its position if the container
/// encloses it, otherwise to its whole transform. Without fire points a
/// rider goes to the container's position. Riders in the turret are not
/// ported.
pub(crate) fn redeploy_occupants(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> io::Result<()> {
    let Some((module, data)) = (0..list.objects[container].modules.len()).find_map(|m| {
        match module_data(list, ctx, container, m) {
            Some(ModuleData::OverlordContain(d)) => Some((m, &d.transport.open)),
            Some(ModuleData::TransportContain(d)) => Some((m, &d.open)),
            Some(ModuleData::RiderChangeContain(d)) => Some((m, &d.transport.open)),
            Some(ModuleData::InternetHackContain(d)) => Some((m, &d.transport.open)),
            _ => None,
        }
    }) else {
        return Ok(());
    };
    let riders = overlord(list, container, module).contained.clone();
    if riders.is_empty() {
        return Ok(());
    }
    if data.passengers_in_turret {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "riders in a turret are not ported",
        ));
    }
    let bones = pristine_bone_transforms(list, ctx, container, b"FIREPOINT", 1, MAX_FIRE_POINTS)?;
    if bones.is_empty() {
        let pos = list.objects[container].position;
        for &rider in riders.iter().rev() {
            set_position(list, ctx, rider, pos)?;
        }
        return Ok(());
    }
    let transform = object_transform(list, ctx, container)?;
    let fire_points: Vec<Matrix3D> = bones
        .iter()
        .map(|bone| Matrix3D::multiply(&transform, bone))
        .collect();
    let mut next = 0;
    for &rider in riders.iter().rev() {
        let m = fire_points[next];
        // OverlordContain::isEnclosingContainerFor: all but its first.
        let enclosing = rider != riders[0];
        if enclosing {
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

/// `TransportContain::update`. The first update makes the initial
/// payload, which is not ported: each rider is put at the art's next
/// fire point (the drawable's bones), which also places its value and
/// threat. Then the riders are healed (an empty transport has none), and
/// `OpenContain::update` forgets who entered, redeploys the riders if the
/// drawable's condition changed (none to redeploy), and has no door
/// closing nor anyone waiting to enter or exit. It updates every frame.
pub(crate) fn update_transport(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    data: &TransportContainModuleData,
) -> io::Result<u32> {
    let contain = overlord(list, object, module);
    if !contain.payload_created {
        if data.initial_payload.count > 0 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "a transport's initial payload is not ported",
            ));
        }
        contain.payload_created = true;
    }
    if !contain.contained.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a transport's riders are not ported",
        ));
    }
    contain.player_entered_mask = 0;
    Ok(UPDATE_SLEEP_NONE)
}
