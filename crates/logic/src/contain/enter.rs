// Based on EA's OverlordContain.cpp, TransportContain.cpp, OpenContain.cpp,
// TunnelContain.cpp, Object.cpp and Thing.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Riders getting in: `OpenContain::addToContain` and its sounds,
//! `Object::onContainedBy`, `RiderChangeContain::onContaining` and
//! `onRemoving`, entering by collision (`OpenContain::onCollide`) and the
//! checks before it (OpenContain.cpp, TransportContain.cpp,
//! RiderChangeContain.cpp).

use super::*;

/// `Weapon::transferNextShotStatsFrom`: refresh the source's status for
/// the current frame (`Weapon::getStatus`, which the original calls), then
/// copy its next shot and reload frames and that status to the other
/// weapon. The source keeps the refreshed status, as in the original.
pub(super) fn transfer_next_shot_stats(
    from: &mut crate::weapon::Weapon,
    to: &mut crate::weapon::Weapon,
    frame: u32,
) {
    let status = from.get_status(frame);
    to.when_we_can_fire_again = from.when_we_can_fire_again;
    to.when_last_reload_started = from.when_last_reload_started;
    to.status = status;
}

/// `TransportContain::onContaining` and `onRemoving`, the post-ship
/// Jarmen Kell fix: a combat bike and the hero salvager it carries swap
/// their secondary weapon's next-shot time, reload start and status.
/// `to_bike` picks the direction (the rider's to the bike as it enters,
/// the bike's to the rider as it leaves).
pub(super) fn transfer_combat_bike_weapon_timer(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    bike: usize,
    rider: usize,
    to_bike: bool,
) {
    let bike_thing = &ctx.things.templates[list.objects[bike].template];
    let rider_thing = &ctx.things.templates[list.objects[rider].template];
    if !kind_of!(bike_thing, "CLIFF_JUMPER")
        || !kind_of!(rider_thing, "HERO")
        || !kind_of!(rider_thing, "SALVAGER")
    {
        return;
    }
    crate::ai::attack::update_weapon_set(list, ctx, bike);
    crate::ai::attack::update_weapon_set(list, ctx, rider);
    // `SECONDARY_WEAPON`.
    const SECONDARY_WEAPON: usize = 1;
    let (source_index, target_index) = if to_bike {
        (rider, bike)
    } else {
        (bike, rider)
    };
    if source_index == target_index {
        return;
    }
    let (source_object, target_object) = list.objects.pair_mut(source_index, target_index);
    let (source_slot, target_slot) = (
        source_object.weapon_set.weapons[SECONDARY_WEAPON].as_mut(),
        target_object.weapon_set.weapons[SECONDARY_WEAPON].as_mut(),
    );
    let (Some(source), Some(target)) = (source_slot, target_slot) else {
        return;
    };
    transfer_next_shot_stats(source, target, ctx.frame);
}

/// `OpenContain::onContaining`'s audio: the container's `SoundEnter`
/// following it, unless its load sounds are off.
pub(super) fn open_contain_on_containing(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    load_sounds_enabled: bool,
) {
    if load_sounds_enabled {
        let id = list.objects[container].id;
        let thing = &ctx.things.templates[list.objects[container].template];
        list.fx_events.object_sound(thing, "SoundEnter", id);
    }
}

/// `OpenContain::onRemoving`: the container's `SoundExit` following it,
/// then the rider's `SoundFallingFromPlane` following the rider.
pub(super) fn open_contain_on_removing(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
) {
    let id = list.objects[container].id;
    let thing = &ctx.things.templates[list.objects[container].template];
    list.fx_events.object_sound(thing, "SoundExit", id);
    let id = list.objects[rider].id;
    let thing = &ctx.things.templates[list.objects[rider].template];
    list.fx_events
        .object_sound(thing, "SoundFallingFromPlane", id);
}

/// `m_loadSoundsEnabled` of a transport's or garrison's contain state.
pub(super) fn load_sounds_enabled(list: &ObjectList, container: usize, module: usize) -> bool {
    match &list.objects[container].modules[module].state {
        ModuleState::Transport(c) | ModuleState::Overlord(c) => c.load_sounds_enabled,
        ModuleState::Garrison(g) => g.contain.load_sounds_enabled,
        _ => true,
    }
}

/// `OpenContain::doLoadSound` (`load` true) or `doUnloadSound`: the
/// container module's `EnterSound` / `ExitSound` following the
/// container, once a frame; loading only while its load sounds are on.
pub(super) fn open_contain_load_sound(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    load: bool,
    load_sounds_enabled: bool,
) {
    if load && !load_sounds_enabled {
        return;
    }
    let Some(data) = module_data(list, ctx, container, module).and_then(open_contain_data) else {
        return;
    };
    let event = if load {
        &data.enter_sound
    } else {
        &data.exit_sound
    };
    let id = list.objects[container].id;
    list.fx_events.object_sound_once_a_frame(event, id);
}

/// `OpenContain::addToContain`, while an overlord is not redirecting:
/// the rider joins the list, leaves the world if the container encloses
/// it, the riders are redeployed, then `onContaining` and the rider's
/// `onContainedBy`. `HelixContain::addToContain` instead designates a
/// portable structure when the Helix carries none: it rides on top, off
/// the list, with the Helix as its container, and nothing else happens; a
/// second portable structure falls back to the transport's list. The drawable's `LOADED` follows the
/// list; the load sounds are off.
pub(crate) fn add_to_contain(
    list: &mut ObjectList,
    container: usize,
    module: usize,
    rider: usize,
    data: &TransportContainModuleData,
    kind: Kind<'_>,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let helix = matches!(
        module_data(list, ctx, container, module),
        Some(ModuleData::HelixContain(_))
    );
    if helix
        && kind_of!(
            &ctx.things.templates[list.objects[rider].template],
            "PORTABLE_STRUCTURE"
        )
        && helix_portable_id(list, container, module).is_none()
    {
        // `HelixContain::addToContain` takes its first portable structure
        // itself: it fools the structure into thinking the Helix is its
        // container, and nothing else. The structure joins no list and
        // `onContaining` never runs, so it is not held or garrisoned.
        set_helix_portable_id(list, container, module, Some(list.objects[rider].id));
        list.set_contained_by(rider, Some(container));
        return Ok(());
    }
    if crate::sticky_bomb::stopped_by_booby_trap(list, ctx, container, rider)? {
        return Ok(());
    }
    if list.objects[rider].contained_by.is_some() {
        return Ok(());
    }
    let thing = &ctx.things.templates[list.objects[rider].template];
    let player = controlling_player(list, ctx, rider);
    let contain = overlord(list, container, module);
    contain.contained.push(rider);
    if kind_of!(thing, "STEALTH_GARRISON") {
        contain.stealth_units_contained += 1;
    }
    overlord(list, container, module).player_entered_mask = 1 << player;
    let enclosing = is_enclosing_container_for(list, container, module, rider);
    if enclosing {
        remove_obj_from_world(list, ctx, rider)?;
    }
    redeploy_occupants(list, ctx, container)?;
    if let Kind::RiderChange(d) = kind {
        rider_change_on_containing(list, ctx, container, module, rider, d)?;
    }

    // TransportContain::onContaining: `OpenContain::onContaining` first,
    // then riders are held, take their extra slots, and may arm the
    // container.
    let load_sounds = overlord(list, container, module).load_sounds_enabled;
    open_contain_on_containing(list, ctx, container, load_sounds);
    set_disabled(list, rider, DISABLED_HELD, ctx);
    let slots = get_transport_slot_count(list, ctx, rider);
    overlord(list, container, module).extra_slots_in_use += slots - 1;
    if data.armed_riders_upgrade_weapon_set {
        let_riders_upgrade_weapon_set(list, ctx, container, module);
    }
    transfer_combat_bike_weapon_timer(list, ctx, container, rider, true);
    // InternetHackContain::onContaining: every rider with an AI is told to
    // hack at once. `privateHackInternet` clears the machine and sets the
    // command source before its `findUpdateModule` fails, so a rider
    // without a `HackInternetAIUpdate` is left idle rather than skipped
    // here (`ai_hack_internet` handles the missing data).
    if let Kind::InternetHack = kind {
        if let Some(ai) = list.objects[rider]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        {
            crate::ai::hack::ai_hack_internet(list, ctx, rider, ai, CommandSource::Ai)?;
        }
    }
    // OverlordContain::onContaining: a portable structure turns on the
    // redirection, and gives the container its experience. Stealth would
    // be granted to it by a stealthed container, which none is yet.
    if let Kind::Overlord(overlord_data) = kind {
        if kind_of!(thing, "PORTABLE_STRUCTURE") {
            overlord(list, container, module).redirection_activated = true;
            if overlord_data.experience_sink_for_rider {
                list.objects[rider].experience_sink = list.objects[container].id;
            }
            debug_assert_eq!(list.objects[container].status & OBJECT_STATUS_STEALTHED, 0);
        }
    }

    // HelixContain::onContaining: the garrisoned version of its weapon.
    if helix {
        crate::weapon::set_weapon_bonus_condition(
            list,
            ctx,
            rider,
            WEAPONBONUSCONDITION_GARRISONED,
            true,
        )?;
    }

    on_contained_by(list, ctx, container, rider, enclosing);
    // `doLoadSound`, after `onContainedBy`.
    let load_sounds = load_sounds_enabled(list, container, module);
    open_contain_load_sound(list, ctx, container, module, true, load_sounds);
    Ok(())
}

/// `Object::onContainedBy`: unselectable, and masked if enclosed; then
/// its look and value are made again (no longer looking).
pub(super) fn on_contained_by(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
    enclosing: bool,
) {
    let frame = ctx.frame;
    list.set_contained_by(rider, Some(container));
    let object = &mut list.objects[rider];
    object.status |= OBJECT_STATUS_UNSELECTABLE;
    if enclosing {
        object.status |= OBJECT_STATUS_MASKED;
    } else {
        object.status &= !OBJECT_STATUS_MASKED;
    }
    object.contained_by_frame = frame;
    handle_partition_cell_maintenance(list, ctx, rider);
}

/// `Object::onRemovedFrom`.
pub(super) fn on_removed_from(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, rider: usize) {
    let o = &mut list.objects[rider];
    o.status &= !(OBJECT_STATUS_MASKED | OBJECT_STATUS_UNSELECTABLE);
    o.contained_by = None;
    o.contained_by_frame = 0;
    handle_partition_cell_maintenance(list, ctx, rider);
}

/// `RiderChangeContain::onContaining`, before the transport's: for its
/// rider entry (none if the rider is like none), the bike takes the
/// entry's weapon set flag, status and locomotor set (the current
/// locomotor chosen for where it is), and the rider's veterancy level,
/// whose experience is then 0. The entry's model condition is the one
/// its weapon set flag implies (another is an error), and its command
/// set is the control bar's. A bike that already made its payload first
/// evacuates the rider it replaces, instantly and exposing stealth
/// garrison riders, then marks itself detected if it is stealthed.
pub(super) fn rider_change_on_containing(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    bike: usize,
    module: usize,
    rider: usize,
    data: &RiderChangeContainModuleData,
) -> io::Result<()> {
    let unsupported = |m: &str| io::Error::new(io::ErrorKind::Unsupported, m.to_owned());
    if overlord(list, bike, module).payload_created {
        // `m_containing`: the rider this one replaces leaves without
        // scuttling the bike. The original keeps it set through the
        // transport's `onContaining` too, which never reads it.
        // `AIUpdateInterface::aiEvacuateInstantly(TRUE, CMD_FROM_AI)`
        // through `aiDoCommand`: a bike that may not respond (asleep under
        // a computer player) or is subdued stays shut; otherwise
        // stealth-garrison riders are exposed and every rider is ordered
        // out at once. The new rider is already on the list but not yet
        // contained by the bike, so its `removeFromContain` does nothing
        // (see `exit_object_via_door`).
        let Some(ai) = crate::pathfind::ai_module(list, bike) else {
            return Err(unsupported(
                "a bike without an AI replacing its rider is not ported",
            ));
        };
        if crate::ai::combat_drop::allowed_to_respond_to_ai_commands(
            list,
            ctx,
            bike,
            ai,
            CommandSource::Ai,
        ) && list.objects[bike].disabled_mask & DISABLED_SUBDUED == 0
        {
            overlord(list, bike, module).containing = true;
            let evacuated = (|| {
                let riders = overlord(list, bike, module).contained.clone();
                for rider in riders {
                    if kind_of!(
                        &ctx.things.templates[list.objects[rider].template],
                        "STEALTH_GARRISON"
                    ) {
                        crate::stealth::mark_as_detected_by_ability(list, ctx, rider)?;
                    }
                }
                order_all_passengers_to_exit(list, ctx, bike, true)
            })();
            overlord(list, bike, module).containing = false;
            evacuated?;
        }
    }
    let Some(info) = rider_info(ctx, data, list.objects[rider].template) else {
        return Ok(());
    };
    let weapon_set = WEAPON_SET_NAMES[info.weapon_set_flag];
    if weapon_set.strip_prefix("WEAPON_") != Some(MODEL_CONDITION_NAMES[info.model_condition]) {
        return Err(unsupported(
            "a bike's rider condition other than its weapon set's is not ported",
        ));
    }
    let o = &mut list.objects[bike];
    o.weapon_set_flags |= 1 << info.weapon_set_flag;
    o.status |= 1 << info.object_status;
    // `Object::setWeaponSetFlag` updates the weapon set at once.
    crate::ai::attack::update_weapon_set(list, ctx, bike);
    if let Some(ai) = crate::pathfind::ai_module(list, bike) {
        let Some(ai_data) = module_data(list, ctx, bike, ai).and_then(ModuleData::ai_update) else {
            return Err(unsupported("a bike's special AI is not ported"));
        };
        let [x, y, _] = list.objects[bike].position;
        let surfaces = list
            .pathfinder
            .valid_surfaces_at(list.objects[bike].layer, x, y);
        let ModuleState::Ai(state) = &mut list.objects[bike].modules[ai].state else {
            unreachable!("an AI module");
        };
        let changed = state.choose_locomotor_set_noting_change(
            ai_data,
            info.locomotor_set,
            ctx.locomotors,
            ctx.frame,
            ctx.random,
            surfaces,
        );
        if changed == Some(true) {
            list.recompute_group_speed_of(bike);
        }
    }
    if list.objects[bike].status & OBJECT_STATUS_STEALTHED != 0 {
        crate::stealth::mark_as_detected_by_ability(list, ctx, bike)?;
    }
    // `setVeterancyLevel(..., FALSE)` and `setExperienceAndLevel(0, FALSE)`:
    // no promotion feedback.
    let level = list.objects[rider].veterancy_level;
    set_veterancy_level_quietly(list, bike, level, ctx)?;
    if ctx.things.templates[list.objects[rider].template].is_trainable {
        set_veterancy_level_quietly(list, rider, 0, ctx)?;
        list.objects[rider].experience = 0;
    }
    Ok(())
}

/// `RiderChangeContain::onRemoving` once `TransportContain::onRemoving` is
/// done: the bike clears the rider entry's weapon set flag and object
/// status, gives the rider its veterancy level and goes back to zero, and
/// is scuttled when the rider is not being replaced. The model condition
/// is the client's. The scuttle frame reuses the bike's unused exit-busy
/// field, as its `isExitBusy` always answers false.
pub(super) fn rider_change_on_removing(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    bike: usize,
    module: usize,
    rider: usize,
    data: &RiderChangeContainModuleData,
) -> io::Result<()> {
    if list.objects[bike].effectively_dead {
        destroy_object(list, ctx, rider)?;
        return Ok(());
    }
    if let Some(info) = rider_info(ctx, data, list.objects[rider].template) {
        let o = &mut list.objects[bike];
        o.weapon_set_flags &= !(1 << info.weapon_set_flag);
        o.status &= !(1 << info.object_status);
        // `Object::clearWeaponSetFlag` updates the weapon set at once.
        crate::ai::attack::update_weapon_set(list, ctx, bike);
        // Transfer experience from the bike to the rider; a null player is
        // game teardown in the original and is not modelled.
        let level = list.objects[bike].veterancy_level;
        set_veterancy_level_quietly(list, rider, level, ctx)?;
        if ctx.things.templates[list.objects[bike].template].is_trainable {
            set_veterancy_level_quietly(list, bike, 0, ctx)?;
            list.objects[bike].experience = 0;
        }
    }
    // Not replacing a rider: the bike is scuttled, unselectable and
    // immobile if it was not already moving. `m_containing` is true only
    // while the replacement rider is taken on.
    if !overlord(list, bike, module).containing {
        let now = ctx.frame;
        let moving = ai_module(list, bike).is_some_and(
            |m| matches!(&list.objects[bike].modules[m].state, ModuleState::Ai(ai) if ai.is_moving()),
        );
        overlord(list, bike, module).frame_exit_not_busy = now;
        let o = &mut list.objects[bike];
        o.status |= OBJECT_STATUS_UNSELECTABLE;
        if !moving {
            o.status |= status_bit!("IMMOBILE");
        }
    }
    Ok(())
}

/// `TransportContain::letRidersUpgradeWeaponSet`: the container takes
/// the `PLAYER_UPGRADE` weapon set while an infantry rider has a weapon
/// that reaches past contact and does damage. (Its loop reads the list's
/// end as a rider, taken to be none.)
pub(super) fn let_riders_upgrade_weapon_set(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
) {
    let riders = overlord(list, container, module).contained.clone();
    let viable = riders.iter().any(|&rider| {
        let thing = &ctx.things.templates[list.objects[rider].template];
        if !kind_of!(thing, "INFANTRY") {
            return false;
        }
        let Some(set) = find_weapon_template_set(thing, list.objects[rider].weapon_set_flags)
        else {
            return false;
        };
        thing.weapon_sets[set]
            .weapons
            .iter()
            .flatten()
            .filter_map(|&key| ctx.weapons.get(key))
            .any(|w| !is_contact_weapon(w) && is_damage_weapon(w))
    });
    let bit = 1
        << WEAPON_SET_NAMES
            .iter()
            .position(|&n| n == "PLAYER_UPGRADE")
            .expect("a weapon set");
    let o = &mut list.objects[container];
    if viable {
        o.weapon_set_flags |= bit;
    } else {
        o.weapon_set_flags &= !bit;
    }
    // `setWeaponSetFlag` and `clearWeaponSetFlag` update the weapon set at
    // once.
    crate::ai::attack::update_weapon_set(list, ctx, container);
}

/// `addToContain` of whatever container the delivery reaches, the capacity
/// asked: the virtual dispatch a delivery's way in takes, so an Overlord's
/// redirection, an Internet Center's auto-hack and the other overrides all
/// run.
pub fn add_to_transport(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    if !is_valid_for_entering(list, ctx, container, rider, true)? {
        return Ok(());
    }
    add_entering(list, ctx, container, rider)
}

pub(super) fn not_enterable(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("entering {what} is not ported"),
    )
}

/// A container's contain module and whether it is a kind that may be entered,
/// for the two questions a unit trying to enter asks of it.
pub(super) fn enterable<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    container: usize,
) -> io::Result<Option<(usize, &'a ModuleData)>> {
    let o = &list.objects[container];
    let nuggets = &ctx.things.templates[o.template].behavior_modules;
    for (module, m) in o.modules.iter().enumerate() {
        let ModuleKind::Behavior(i) = m.kind else {
            continue;
        };
        if nuggets[i].is_contain() {
            return Ok(module_data(list, ctx, container, module).map(|data| (module, data)));
        }
    }
    Ok(None)
}

/// `isValidContainerFor`, with its overrides, by the kind of container; a
/// heal pad is asked by itself ([`open_is_valid_for_rider`]), and those not
/// entered yet are named.
pub(crate) fn is_valid_for_entering(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
    check_capacity: bool,
) -> io::Result<bool> {
    let Some((module, data)) = enterable(list, ctx, container)? else {
        return Ok(false);
    };
    let transport = |d, kind| {
        is_valid_container_for(list, container, module, rider, d, kind, ctx, check_capacity)
    };
    Ok(match data {
        ModuleData::TransportContain(d) => transport(d, Kind::Transport),
        ModuleData::InternetHackContain(d) => transport(&d.transport, Kind::InternetHack),
        ModuleData::RiderChangeContain(d) => transport(&d.transport, Kind::RiderChange(d)),
        ModuleData::GarrisonContain(d) => {
            garrison_is_valid(list, ctx, container, rider, d, check_capacity)
        }
        ModuleData::HealContain(d) => open_is_valid_for_rider(list, ctx, container, rider, &d.open),
        ModuleData::OverlordContain(d) => {
            // `OverlordContain::isValidContainerFor` forwards to the contain
            // of its first rider while redirecting.
            if let Some((rider_container, _)) = redirected_contain(list, ctx, container, module) {
                return is_valid_for_entering(list, ctx, rider_container, rider, check_capacity);
            }
            transport(&d.transport, Kind::Overlord(d))
        }
        // `HelixContain::isValidContainerFor`: a portable structure is
        // valid while the Helix carries none; everyone else asks the
        // transport.
        ModuleData::HelixContain(d) => transport(&d.transport, Kind::Helix),
        // TunnelTracker::isValidContainerFor: all units but aircraft.
        ModuleData::TunnelContain(_) | ModuleData::CaveContain(_) => {
            let thing = &ctx.things.templates[list.objects[rider].template];
            let tunnels = tunnel_system(list, ctx, container);
            tunnels.is_some_and(|t| {
                !kind_of!(thing, "AIRCRAFT")
                    && (!check_capacity || (t.contained.len() as i32) < ctx.max_tunnel_capacity)
            })
        }
        // `ParachuteContain::isValidContainerFor`: one rider whatever the
        // capacity check asks.
        ModuleData::ParachuteContain(d) => {
            crate::parachute::is_valid_container_for(list, ctx, container, module, rider, d)
        }
        _ => return Err(not_enterable("this kind of container")),
    })
}

/// `OpenContain::isValidContainerFor`: the kinds, and the relationship of the
/// rider to the container.
pub(super) fn open_is_valid_for_rider(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
    open: &iron_dunes_data::module::OpenContainModuleData,
) -> bool {
    let thing = &ctx.things.templates[list.objects[rider].template];
    if thing.kind_of & open.allow_inside_kind_of == 0
        || thing.kind_of & open.forbid_inside_kind_of != 0
    {
        return false;
    }
    match relationship(list, ctx, rider, container) {
        Relationship::Allies => open.allow_allies_inside,
        Relationship::Enemies => open.allow_enemies_inside,
        Relationship::Neutral => open.allow_neutral_inside,
    }
}

/// `GarrisonContain::isValidContainerFor`: nothing dead, nor really damaged
/// unless it stands until destroyed; no one who may not garrison; and room.
pub(super) fn garrison_is_valid(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
    d: &GarrisonContainModuleData,
    check_capacity: bool,
) -> bool {
    if !open_is_valid_for_rider(list, ctx, container, rider, &d.open) {
        return false;
    }
    let o = &list.objects[container];
    let thing = &ctx.things.templates[o.template];
    if crate::body::health(o) <= 0.0
        || (crate::body::damage_state(list, container) == BODY_REALLY_DAMAGED
            && !kind_of!(thing, "GARRISONABLE_UNTIL_DESTROYED"))
    {
        return false;
    }
    if kind_of!(
        &ctx.things.templates[list.objects[rider].template],
        "NO_GARRISON"
    ) {
        return false;
    }
    !check_capacity || contain_count(list, ctx, container) < d.open.contain_max as usize
}

/// `addToContain` of a unit entering, without asking: the kind of container
/// decides how.
pub(crate) fn add_entering(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    let Some((module, data)) = enterable(list, ctx, container)? else {
        return Ok(());
    };
    match data {
        ModuleData::TransportContain(d) => {
            add_to_contain(list, container, module, rider, d, Kind::Transport, ctx)
        }
        ModuleData::InternetHackContain(d) => add_to_contain(
            list,
            container,
            module,
            rider,
            &d.transport,
            Kind::InternetHack,
            ctx,
        ),
        ModuleData::RiderChangeContain(d) => add_to_contain(
            list,
            container,
            module,
            rider,
            &d.transport,
            Kind::RiderChange(d),
            ctx,
        ),
        ModuleData::HelixContain(d) => add_to_contain(
            list,
            container,
            module,
            rider,
            &d.transport,
            Kind::Helix,
            ctx,
        ),
        ModuleData::GarrisonContain(d) => add_to_garrison(list, ctx, container, module, rider, d),
        ModuleData::HealContain(_) => add_to_heal(list, ctx, container, rider),
        ModuleData::OverlordContain(d) => {
            // `OverlordContain::addToContain` forwards to the contain of its
            // first rider while redirecting.
            if let Some((rider_container, _)) = redirected_contain(list, ctx, container, module) {
                return add_entering(list, ctx, rider_container, rider);
            }
            add_to_contain(
                list,
                container,
                module,
                rider,
                &d.transport,
                Kind::Overlord(d),
                ctx,
            )
        }
        ModuleData::TunnelContain(_) | ModuleData::CaveContain(_) => {
            add_to_tunnel(list, ctx, container, rider)
        }
        ModuleData::ParachuteContain(_) => {
            crate::parachute::add_to_contain(list, ctx, container, module, rider)
        }
        _ => Err(not_enterable("this kind of container")),
    }
}

/// The list `OpenContain::onCollide` walks: the collided module's own
/// `m_containList`, which is a transport's or overlord's contained list, a
/// garrison's, or the objects a heal pad holds. A tunnel or cave keeps its
/// riders on the tunnel tracker, not on the module's list, so it sees none.
pub(super) fn on_collide_riders(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> Vec<usize> {
    let o = &list.objects[container];
    let nuggets = &ctx.things.templates[o.template].behavior_modules;
    let Some(module) = o
        .modules
        .iter()
        .position(|m| matches!(m.kind, ModuleKind::Behavior(i) if nuggets[i].is_contain()))
    else {
        return Vec::new();
    };
    match &o.modules[module].state {
        ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
            contain.contained.clone()
        }
        ModuleState::Garrison(state) => state.contain.contained.clone(),
        ModuleState::OpenContain { .. } => match contain_module_data(list, ctx, container) {
            Some(ModuleData::HealContain(_)) => heal_riders(list, container),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// `OpenContain::onCollide`: only an AI object trying to enter this one, once
/// riders of other players are put out, and with room. The original advances
/// its iterator before the rider can change the list; the riders are copied
/// first for the same reason.
pub(crate) fn on_collide(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    other: usize,
) -> io::Result<()> {
    let Some(ai) = ai_module(list, other) else {
        return Ok(());
    };
    let ModuleState::Ai(state) = &list.objects[other].modules[ai].state else {
        unreachable!("an AI module");
    };
    // `AIUpdateInterface::getEnterTarget` (`ea-AIUpdate.cpp:4292-4302`): in
    // `AI_ENTER`, `AI_GUARD_TUNNEL_NETWORK` or `AI_GET_REPAIRED`, the
    // machine's goal object. A tunnel guard's return stage, an
    // `AIEnterState`, keeps the tunnel as that goal, so the guard goes in
    // when it touches the tunnel. The port has no `AI_GET_REPAIRED` state.
    let id = list.objects[container].id;
    let enter_target = match state.machine.as_ref() {
        Some(machine) => match &machine.state {
            crate::module::AiStateId::Enter(enter) => enter.goal,
            crate::module::AiStateId::Guard(guard) if guard.tunnel_network => machine.goal_object,
            _ => crate::object::INVALID_ID,
        },
        None => crate::object::INVALID_ID,
    };
    if enter_target != id {
        return Ok(());
    }
    let them = controlling_player(list, ctx, other);
    let riders = on_collide_riders(list, ctx, container);
    for rider in riders {
        if controlling_player(list, ctx, rider) == them {
            continue;
        }
        // `removeFromContain(rider, TRUE)` and the AI path both expose a
        // stealthed garrison rider before it leaves; the AI path cannot take
        // the flag, so `markAsDetected` comes first.
        if kind_of!(
            &ctx.things.templates[list.objects[rider].template],
            "STEALTH_GARRISON"
        ) {
            crate::stealth::mark_as_detected_by_ability(list, ctx, rider)?;
        }
        if let Some(module) = ai_module(list, rider) {
            crate::ai::deliver::ai_exit_from(list, ctx, rider, module, CommandSource::Ai, None)?;
        } else {
            remove_from_contain(list, ctx, container, rider)?;
        }
    }
    if is_valid_for_entering(list, ctx, container, other, true)? {
        add_entering(list, ctx, container, other)?;
    }
    Ok(())
}
