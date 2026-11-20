// Based on EA's AutoHealBehavior.cpp, BattleBusSlowDeathBehavior.cpp,
// BridgeBehavior.cpp, BridgeScaffoldBehavior.cpp, BridgeTowerBehavior.cpp,
// BunkerBusterBehavior.cpp, DumbProjectileBehavior.cpp,
// FireWeaponWhenDamagedBehavior.cpp, FireWeaponWhenDeadBehavior.cpp,
// GenerateMinefieldBehavior.cpp, GrantStealthBehavior.cpp,
// InstantDeathBehavior.cpp, JetSlowDeathBehavior.cpp, MinefieldBehavior.cpp,
// NeutonBlastBehavior.cpp, OverchargeBehavior.cpp, ParkingPlaceBehavior.cpp,
// PoisonedBehavior.cpp, PropagandaTowerBehavior.cpp, RebuildHoleBehavior.cpp,
// SlowDeathBehavior.cpp, SpawnBehavior.cpp,
// SupplyWarehouseCripplingBehavior.cpp, TechBuildingBehavior.cpp (in
// Source/GameLogic/Object/Behavior/), and HelicopterSlowDeathUpdate.cpp,
// NeutronMissileSlowDeathUpdate.cpp and HordeUpdate.cpp (in
// Source/GameLogic/Object/Update/); each class's xfer. See
// reference/checkouts/ea/GeneralsMD/Code/GameEngine/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The `Behavior` directory's module classes' `xfer`s, with the slow
//! deaths and the horde update that the update directory derives from
//! them.
//!
//! `PhysicsBehavior` and `CountermeasuresBehavior` are the update family's.
//! `FlightDeckBehavior` derives from `AIUpdateInterface`, whose `xfer` is
//! the AI family's, and the port keeps the deck in the AI state; the AI
//! family writes it.
//! `POWTruckBehavior`, `PrisonBehavior` and `PropagandaCenterBehavior` are
//! compiled only with `ALLOW_SURRENDER`, which retail leaves off.
use super::{behavior_module, die_module, update_module, upgrade_mux, ModuleXfer, ModuleXferArgs};
use crate::module::{ModuleState, ParkingPlace};
use crate::object::{ObjectId, INVALID_ID};
use crate::object_xfer::{invalid, version, xfer_enum};
use crate::weapon::Weapon;
use oxide_hour_core::xfer::{Coord3D, Xfer, XferMode};
use oxide_hour_data::module::ModuleData;
use std::io;

pub(super) fn lookup(class: &[u8]) -> Option<ModuleXfer> {
    Some(match class {
        b"AutoHealBehavior" => ModuleXfer::retail(auto_heal),
        b"BattleBusSlowDeathBehavior" => ModuleXfer::retail(battle_bus_slow_death),
        b"BridgeBehavior" => ModuleXfer::retail(bridge),
        b"BridgeScaffoldBehavior" => ModuleXfer::retail(bridge_scaffold),
        b"BridgeTowerBehavior" => ModuleXfer::retail(bridge_tower),
        b"BunkerBusterBehavior" => ModuleXfer::with_extras(bunker_buster, bunker_buster_extras),
        b"DumbProjectileBehavior" => {
            ModuleXfer::with_extras(dumb_projectile, dumb_projectile_extras)
        }
        b"FireWeaponWhenDamagedBehavior" => ModuleXfer::retail(fire_weapon_when_damaged),
        b"FireWeaponWhenDeadBehavior" => ModuleXfer::retail(fire_weapon_when_dead),
        b"GenerateMinefieldBehavior" => ModuleXfer::retail(generate_minefield),
        b"GrantStealthBehavior" => ModuleXfer::retail(grant_stealth),
        b"HelicopterSlowDeathBehavior" => ModuleXfer::retail(helicopter_slow_death),
        b"HordeUpdate" => ModuleXfer::with_extras(horde, horde_extras),
        b"InstantDeathBehavior" => ModuleXfer::retail(instant_death),
        b"JetSlowDeathBehavior" => ModuleXfer::retail(jet_slow_death),
        b"MinefieldBehavior" => ModuleXfer::with_extras(minefield, minefield_extras),
        b"NeutronBlastBehavior" | b"TechBuildingBehavior" => ModuleXfer::retail(plain_update),
        b"NeutronMissileSlowDeathBehavior" => ModuleXfer::retail(neutron_missile_slow_death),
        b"OverchargeBehavior" => ModuleXfer::retail(overcharge),
        b"ParkingPlaceBehavior" => ModuleXfer::with_extras(parking_place, parking_place_extras),
        b"PoisonedBehavior" => ModuleXfer::retail(poisoned),
        b"PropagandaTowerBehavior" => ModuleXfer::retail(propaganda_tower),
        b"RebuildHoleBehavior" => ModuleXfer::retail(rebuild_hole),
        b"SlowDeathBehavior" => ModuleXfer::retail(slow_death),
        b"SpawnBehavior" => ModuleXfer::with_extras(spawn, spawn_extras),
        b"SupplyWarehouseCripplingBehavior" => ModuleXfer::retail(supply_warehouse_crippling),
        _ => return None,
    })
}

fn wrong_state(class: &str) -> io::Error {
    invalid(format!("a {class} without its state"))
}

/// A `Coord3D` held as an array.
fn xfer_coord(xfer: &mut dyn Xfer, coord: &mut [f32; 3]) -> io::Result<()> {
    let [x, y, z] = *coord;
    let mut c = Coord3D { x, y, z };
    xfer.xfer_coord3d(&mut c)?;
    *coord = [c.x, c.y, c.z];
    Ok(())
}

/// A client `ParticleSystemID` (`xferUser`, four bytes). The port makes
/// no particle systems, so it writes `INVALID_PARTICLE_SYSTEM_ID`, and a
/// load ignores the value.
fn client_particle_system(xfer: &mut dyn Xfer) -> io::Result<()> {
    let mut id = 0u32;
    xfer.xfer_unsigned_int(&mut id)
}

/// An `ObjectID` count as a byte, then each ID: retail truncates the
/// count but writes every ID.
fn xfer_id_list_u8(xfer: &mut dyn Xfer, ids: &mut Vec<ObjectId>) -> io::Result<()> {
    let mut count = ids.len() as u8;
    xfer.xfer_unsigned_byte(&mut count)?;
    if xfer.mode() == XferMode::Save {
        for id in ids.iter_mut() {
            xfer.xfer_object_id(id)?;
        }
    } else {
        ids.clear();
        for _ in 0..count {
            let mut id = INVALID_ID;
            xfer.xfer_object_id(&mut id)?;
            ids.push(id);
        }
    }
    Ok(())
}

/// A class whose own `xfer` adds only its version to `UpdateModule::xfer`:
/// `NeutronBlastBehavior::xfer` (`NeutonBlastBehavior.cpp:181`) and
/// `TechBuildingBehavior::xfer` (`TechBuildingBehavior.cpp:159`).
fn plain_update(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)
}

/// `AutoHealBehavior::xfer` version 1 (`AutoHealBehavior.cpp:344`): the
/// update module, the upgrade mux, the client's radius particle system,
/// `m_soonestHealFrame` and `m_stopped`.
fn auto_heal(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    upgrade_mux(xfer, args)?;
    client_particle_system(xfer)?;
    let ModuleState::AutoHeal {
        soonest_heal_frame,
        stopped,
    } = args.state()
    else {
        return Err(wrong_state("AutoHealBehavior"));
    };
    xfer.xfer_unsigned_int(soonest_heal_frame)?;
    xfer.xfer_bool(stopped)
}

/// `BridgeBehavior::xfer` version 1 (`BridgeBehavior.cpp:1384`): the
/// update module, the tower IDs, the scaffold flag and list, and
/// `m_deathFrame`. The port does not model the scaffolding (see
/// `bridge.rs`): it writes none, and a load ignores what it reads. The
/// load's `setBridgeObjectID` and `setTowerObjectID` on the terrain's
/// bridge have nothing to set, as the port finds a bridge's towers through
/// this module.
fn bridge(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let ModuleState::Bridge {
        towers,
        death_frame,
    } = args.state()
    else {
        return Err(wrong_state("BridgeBehavior"));
    };
    bridge_fields(xfer, towers, death_frame)
}

fn bridge_fields(
    xfer: &mut dyn Xfer,
    towers: &mut [ObjectId; 4],
    death_frame: &mut u32,
) -> io::Result<()> {
    for tower in towers.iter_mut() {
        xfer.xfer_object_id(tower)?;
    }
    let mut scaffold_present = false;
    xfer.xfer_bool(&mut scaffold_present)?;
    let mut count = 0u16;
    xfer.xfer_unsigned_short(&mut count)?;
    if xfer.mode() == XferMode::Load {
        for _ in 0..count {
            let mut id = INVALID_ID;
            xfer.xfer_object_id(&mut id)?;
        }
    }
    xfer.xfer_unsigned_int(death_frame)
}

/// `BridgeScaffoldBehavior::xfer` version 1 (`BridgeScaffoldBehavior.cpp:
/// 319`): the update module, then the motion and its points and speeds.
/// The port makes no scaffolds; it writes the constructor's values
/// (`STM_STILL`, zero points, speeds of 1), and a load ignores them.
fn bridge_scaffold(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let mut target_motion = 0usize;
    xfer_enum(xfer, &mut target_motion)?;
    for _ in 0..3 {
        xfer_coord(xfer, &mut [0.0; 3])?;
    }
    xfer.xfer_real(&mut 1.0)?;
    xfer.xfer_real(&mut 1.0)?;
    xfer_coord(xfer, &mut [0.0; 3])
}

/// `BridgeTowerBehavior::xfer` version 1 (`BridgeTowerBehavior.cpp:307`):
/// the behavior module, `m_bridgeID` and `m_type` (an enum).
fn bridge_tower(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    behavior_module(xfer)?;
    let ModuleState::BridgeTower { bridge, tower_type } = args.state() else {
        return Err(wrong_state("BridgeTowerBehavior"));
    };
    xfer.xfer_object_id(bridge)?;
    let mut ty = usize::from(*tower_type);
    xfer_enum(xfer, &mut ty)?;
    *tower_type = u8::try_from(ty).map_err(|_| invalid("a bridge tower type"))?;
    Ok(())
}

/// `BunkerBusterBehavior::xfer` version 1 (`BunkerBusterBehavior.cpp:275`):
/// the update module alone.
fn bunker_buster(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)
}

/// `m_victimID`, which retail's layout leaves out.
fn bunker_buster_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let ModuleState::BunkerBuster { victim } = args.state() else {
        return Err(wrong_state("BunkerBusterBehavior"));
    };
    xfer.xfer_object_id(victim)
}

/// `DumbProjectileBehavior::xfer` version 1 (`DumbProjectileBehavior.cpp:
/// 733`): the update module, the launcher and victim, the flight path's
/// segments, speed, start and end, the detonation weapon's name and
/// `m_lifespanFrame`.
fn dumb_projectile(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let ModuleXferArgs {
        list,
        ctx,
        object,
        module,
    } = args;
    let ModuleState::DumbProjectile(p) = &mut list.objects[*object].modules[*module].state else {
        return Err(wrong_state("DumbProjectileBehavior"));
    };
    xfer.xfer_object_id(&mut p.launcher)?;
    xfer.xfer_object_id(&mut p.victim)?;
    xfer.xfer_int(&mut p.flight_path_segments)?;
    xfer.xfer_real(&mut p.flight_path_speed)?;
    xfer_coord(xfer, &mut p.flight_path_start)?;
    xfer_coord(xfer, &mut p.flight_path_end)?;
    let mut name = p
        .detonation_weapon
        .and_then(|key| ctx.name_keys.key_to_name(key))
        .map(<[u8]>::to_vec)
        .unwrap_or_default();
    xfer.xfer_ascii_string(&mut name)?;
    if xfer.mode() == XferMode::Load {
        p.detonation_weapon = if name.is_empty() {
            None
        } else {
            let key = ctx.name_keys.name_to_key(&name);
            if ctx.weapons.get(key).is_none() {
                return Err(invalid(format!(
                    "DumbProjectileBehavior::xfer - Unknown weapon template '{}'",
                    String::from_utf8_lossy(&name)
                )));
            }
            Some(key)
        };
    }
    xfer.xfer_unsigned_int(&mut p.lifespan_frame)
}

/// The flight path itself and the step along it, the extra bonus flags
/// and whether it has detonated, which retail's layout leaves out.
fn dumb_projectile_extras(
    xfer: &mut dyn Xfer,
    args: &mut ModuleXferArgs<'_, '_>,
) -> io::Result<()> {
    let ModuleState::DumbProjectile(p) = args.state() else {
        return Err(wrong_state("DumbProjectileBehavior"));
    };
    dumb_projectile_extra_fields(xfer, p)
}

fn dumb_projectile_extra_fields(
    xfer: &mut dyn Xfer,
    p: &mut crate::projectile::DumbProjectile,
) -> io::Result<()> {
    let mut count = u32::try_from(p.flight_path.len()).map_err(|_| invalid("a long path"))?;
    xfer.xfer_unsigned_int(&mut count)?;
    if xfer.mode() == XferMode::Load {
        p.flight_path = vec![[0.0; 3]; count as usize];
    }
    for point in &mut p.flight_path {
        xfer_coord(xfer, point)?;
    }
    xfer.xfer_int(&mut p.current_flight_path_step)?;
    xfer.xfer_unsigned_int(&mut p.extra_bonus_flags)?;
    xfer.xfer_bool(&mut p.has_detonated)
}

/// A weapon behind its presence flag (`xferSnapshot` of a `Weapon`, made
/// in `PRIMARY_WEAPON`'s slot). The port makes the same weapons from the
/// same data, so a present weapon the port lacks is invalid.
fn xfer_optional_weapon(
    xfer: &mut dyn Xfer,
    weapon: &mut Option<Weapon>,
    ctx: &mut crate::object::NewObjectContext<'_>,
) -> io::Result<()> {
    let mut present = weapon.is_some();
    xfer.xfer_bool(&mut present)?;
    match (present, weapon.as_mut()) {
        (false, None) => Ok(()),
        (true, Some(weapon)) => crate::object_xfer::xfer_weapon(xfer, weapon, 0, ctx),
        _ => Err(invalid("a weapon present in the save but not the module")),
    }
}

/// `FireWeaponWhenDamagedBehavior::xfer` version 1
/// (`FireWeaponWhenDamagedBehavior.cpp:287`): the update module, the
/// upgrade mux, then the four reaction weapons and the four continuous
/// ones, pristine to rubble, each behind its presence flag.
fn fire_weapon_when_damaged(
    xfer: &mut dyn Xfer,
    args: &mut ModuleXferArgs<'_, '_>,
) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    upgrade_mux(xfer, args)?;
    let ModuleXferArgs {
        list,
        ctx,
        object,
        module,
    } = args;
    let ModuleState::FireWhenDamaged {
        reaction,
        continuous,
    } = &mut list.objects[*object].modules[*module].state
    else {
        return Err(wrong_state("FireWeaponWhenDamagedBehavior"));
    };
    for weapon in reaction.iter_mut().chain(continuous.iter_mut()) {
        xfer_optional_weapon(xfer, weapon, ctx)?;
    }
    Ok(())
}

/// `FireWeaponWhenDeadBehavior::xfer` version 1
/// (`FireWeaponWhenDeadBehavior.cpp:140`): the behavior module and the
/// upgrade mux.
fn fire_weapon_when_dead(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    behavior_module(xfer)?;
    upgrade_mux(xfer, args)
}

/// `GenerateMinefieldBehavior::xfer` version 1
/// (`GenerateMinefieldBehavior.cpp:523`): the behavior module, the upgrade
/// mux, `m_generated`, `m_hasTarget`, `m_upgraded`, `m_target` and the
/// mines' IDs behind a byte count.
fn generate_minefield(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    behavior_module(xfer)?;
    upgrade_mux(xfer, args)?;
    let ModuleState::GenerateMinefield(g) = args.state() else {
        return Err(wrong_state("GenerateMinefieldBehavior"));
    };
    generate_minefield_fields(xfer, g)
}

fn generate_minefield_fields(
    xfer: &mut dyn Xfer,
    g: &mut crate::minefield::GenerateMinefield,
) -> io::Result<()> {
    xfer.xfer_bool(&mut g.generated)?;
    xfer.xfer_bool(&mut g.has_target)?;
    xfer.xfer_bool(&mut g.upgraded)?;
    xfer_coord(xfer, &mut g.target)?;
    xfer_id_list_u8(xfer, &mut g.mine_list)
}

/// `GrantStealthBehavior::xfer` version 1 (`GrantStealthBehavior.cpp:225`):
/// the update module, the client's radius particle system and
/// `m_currentScanRadius`.
fn grant_stealth(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    client_particle_system(xfer)?;
    let ModuleState::GrantStealth {
        current_scan_radius,
    } = args.state()
    else {
        return Err(wrong_state("GrantStealthBehavior"));
    };
    xfer.xfer_real(current_scan_radius)
}

/// `HordeUpdate::xfer` version 1 (`Update/HordeUpdate.cpp:413`): the update
/// module, `m_inHorde` and `m_hasFlag`.
fn horde(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let ModuleState::Horde {
        in_horde, has_flag, ..
    } = args.state()
    else {
        return Err(wrong_state("HordeUpdate"));
    };
    xfer.xfer_bool(in_horde)?;
    xfer.xfer_bool(has_flag)
}

/// `m_lastHordeRefreshFrame` and `m_trueHordeMember`, which retail's
/// layout leaves out.
fn horde_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let ModuleState::Horde {
        last_horde_refresh_frame,
        true_horde_member,
        ..
    } = args.state()
    else {
        return Err(wrong_state("HordeUpdate"));
    };
    xfer.xfer_unsigned_int(last_horde_refresh_frame)?;
    xfer.xfer_bool(true_horde_member)
}

/// `InstantDeathBehavior::xfer` version 1 (`InstantDeathBehavior.cpp:193`):
/// the die module alone.
fn instant_death(xfer: &mut dyn Xfer, _args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    die_module(xfer)
}

/// `MinefieldBehavior::xfer` version 1 (`MinefieldBehavior.cpp:641`): the
/// update module, the mines left, the death check frame, the scoot, the
/// three flags, then `MAX_IMMUNITY` as a byte and each immune object and
/// its collide time. A load clears `m_detonators`; the port's extras then
/// put them back.
fn minefield(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let ModuleState::Minefield(m) = args.state() else {
        return Err(wrong_state("MinefieldBehavior"));
    };
    minefield_fields(xfer, m)
}

fn minefield_fields(xfer: &mut dyn Xfer, m: &mut crate::minefield::Minefield) -> io::Result<()> {
    xfer.xfer_unsigned_int(&mut m.virtual_mines_remaining)?;
    xfer.xfer_unsigned_int(&mut m.next_death_check_frame)?;
    xfer.xfer_unsigned_int(&mut m.scoot_frames_left)?;
    xfer_coord(xfer, &mut m.scoot_vel)?;
    xfer_coord(xfer, &mut m.scoot_accel)?;
    xfer.xfer_bool(&mut m.ignore_damage)?;
    xfer.xfer_bool(&mut m.regenerates)?;
    xfer.xfer_bool(&mut m.draining)?;
    let mut max_immunity = m.immunes.len() as u8;
    xfer.xfer_unsigned_byte(&mut max_immunity)?;
    if usize::from(max_immunity) != m.immunes.len() {
        return Err(invalid(
            "MinefieldBehavior::xfer - MAX_IMMUNITY has changed size",
        ));
    }
    for (id, collide_time) in &mut m.immunes {
        xfer.xfer_object_id(id)?;
        xfer.xfer_unsigned_int(collide_time)?;
    }
    if xfer.mode() == XferMode::Load {
        m.detonators.clear();
    }
    Ok(())
}

/// `m_detonators`, which retail's load clears.
fn minefield_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let ModuleState::Minefield(m) = args.state() else {
        return Err(wrong_state("MinefieldBehavior"));
    };
    minefield_extra_fields(xfer, m)
}

fn minefield_extra_fields(
    xfer: &mut dyn Xfer,
    m: &mut crate::minefield::Minefield,
) -> io::Result<()> {
    let mut count = u32::try_from(m.detonators.len()).map_err(|_| invalid("detonators"))?;
    xfer.xfer_unsigned_int(&mut count)?;
    if xfer.mode() == XferMode::Load {
        m.detonators = vec![(INVALID_ID, [0.0; 3]); count as usize];
    }
    for (id, pos) in &mut m.detonators {
        xfer.xfer_object_id(id)?;
        xfer_coord(xfer, pos)?;
    }
    Ok(())
}

/// `OverchargeBehavior::xfer` version 1 (`OverchargeBehavior.cpp:299`): the
/// update module and `m_overchargeActive`.
fn overcharge(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let ModuleState::Overcharge { active } = args.state() else {
        return Err(wrong_state("OverchargeBehavior"));
    };
    xfer.xfer_bool(active)
}

/// `ParkingPlaceBehavior::xfer` version 3 (`ParkingPlaceBehavior.cpp:912`):
/// the update module; a load then builds the spaces and runways from the
/// bones (`buildInfo`) before it reads, so that only what fits is kept.
/// Then each space's occupant and exit reservation, each runway's user,
/// next in line and whether it was in line, and the healees with their
/// start frames, each list behind a byte count; the helicopter rally
/// point (the module's rally point) from version 2, and `m_nextHealFrame`
/// from version 3 (0 for an older save). The port keeps no heal start
/// frame, which nothing reads: it writes 0.
fn parking_place(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let v = version(xfer, 3)?;
    update_module(xfer, args)?;
    if xfer.mode() == XferMode::Load {
        if !matches!(args.state(), ModuleState::ParkingPlace(_)) {
            return Err(wrong_state("ParkingPlaceBehavior"));
        }
        crate::parking_place::build_info_on_load(
            &mut *args.list,
            &*args.ctx,
            args.object,
            args.module,
        )?;
    }
    let module = args.module();
    let ModuleState::ParkingPlace(p) = &mut module.state else {
        return Err(wrong_state("ParkingPlaceBehavior"));
    };
    parking_place_fields(xfer, v, p, &mut module.rally_point)
}

fn parking_place_fields(
    xfer: &mut dyn Xfer,
    v: u8,
    p: &mut ParkingPlace,
    rally_point: &mut Option<[f32; 3]>,
) -> io::Result<()> {
    let load = xfer.mode() == XferMode::Load;
    let mut spaces = p.spaces.len() as u8;
    xfer.xfer_unsigned_byte(&mut spaces)?;
    for i in 0..usize::from(spaces) {
        let mut id = p.spaces.get(i).map_or(INVALID_ID, |s| s.object_in_space);
        let mut reserved = p.spaces.get(i).is_some_and(|s| s.reserved_for_exit);
        xfer.xfer_object_id(&mut id)?;
        xfer.xfer_bool(&mut reserved)?;
        if let (true, Some(space)) = (load, p.spaces.get_mut(i)) {
            space.object_in_space = id;
            space.reserved_for_exit = reserved;
        }
    }
    let mut runways = p.runways.len() as u8;
    xfer.xfer_unsigned_byte(&mut runways)?;
    for i in 0..usize::from(runways) {
        let r = p.runways.get(i);
        let mut in_use_by = r.map_or(INVALID_ID, |r| r.in_use_by);
        let mut next = r.map_or(INVALID_ID, |r| r.next_in_line_for_takeoff);
        let mut was_in_line = r.is_some_and(|r| r.was_in_line);
        xfer.xfer_object_id(&mut in_use_by)?;
        xfer.xfer_object_id(&mut next)?;
        xfer.xfer_bool(&mut was_in_line)?;
        if let (true, Some(runway)) = (load, p.runways.get_mut(i)) {
            runway.in_use_by = in_use_by;
            runway.next_in_line_for_takeoff = next;
            runway.was_in_line = was_in_line;
        }
    }
    let mut heals = p.healing.len() as u8;
    xfer.xfer_unsigned_byte(&mut heals)?;
    if load {
        p.healing.clear();
    }
    for i in 0..usize::from(heals) {
        let mut id = p.healing.get(i).copied().unwrap_or(INVALID_ID);
        let mut heal_start_frame = 0u32;
        xfer.xfer_object_id(&mut id)?;
        xfer.xfer_unsigned_int(&mut heal_start_frame)?;
        if load {
            p.healing.push(id);
        }
    }
    if v >= 2 {
        let mut point = rally_point.unwrap_or([0.0; 3]);
        let mut exists = rally_point.is_some();
        xfer_coord(xfer, &mut point)?;
        xfer.xfer_bool(&mut exists)?;
        if load {
            *rally_point = exists.then_some(point);
        }
    }
    if v >= 3 {
        xfer.xfer_unsigned_int(&mut p.next_heal_frame)?;
    } else if load {
        p.next_heal_frame = 0;
    }
    Ok(())
}

/// Whether the spaces were built (`m_gotInfo`), which retail rebuilds on
/// load. A load that built them from the bones for a module whose save had
/// none drops them again.
fn parking_place_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let ModuleState::ParkingPlace(p) = args.state() else {
        return Err(wrong_state("ParkingPlaceBehavior"));
    };
    let mut got_info = p.got_info;
    xfer.xfer_bool(&mut got_info)?;
    if xfer.mode() == XferMode::Load && !got_info && p.got_info {
        p.got_info = false;
        p.spaces.clear();
        p.runways.clear();
    }
    Ok(())
}

/// `PoisonedBehavior::xfer` version 2 (`PoisonedBehavior.cpp:213`): the
/// update module, the damage frame, the overall stop frame, the damage
/// amount, and from version 2 the death type (an enum).
fn poisoned(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let v = version(xfer, 2)?;
    update_module(xfer, args)?;
    let ModuleState::Poisoned(p) = args.state() else {
        return Err(wrong_state("PoisonedBehavior"));
    };
    poisoned_fields(xfer, v, p)
}

fn poisoned_fields(
    xfer: &mut dyn Xfer,
    v: u8,
    p: &mut crate::poison::PoisonedState,
) -> io::Result<()> {
    xfer.xfer_unsigned_int(&mut p.damage_frame)?;
    xfer.xfer_unsigned_int(&mut p.overall_stop_frame)?;
    xfer.xfer_real(&mut p.damage_amount)?;
    if v >= 2 {
        xfer_enum(xfer, &mut p.death_type)?;
    }
    Ok(())
}

/// `PropagandaTowerBehavior::xfer` version 1
/// (`PropagandaTowerBehavior.cpp:577`): the update module, `m_lastScanFrame`
/// and the inside list's IDs behind a short count. Retail's load puts each
/// at the head of its list, reversing it; the port keeps the saved order,
/// so that a load gives back the state it saved.
fn propaganda_tower(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let ModuleState::PropagandaTower(t) = args.state() else {
        return Err(wrong_state("PropagandaTowerBehavior"));
    };
    propaganda_tower_fields(xfer, t)
}

fn propaganda_tower_fields(
    xfer: &mut dyn Xfer,
    t: &mut crate::propaganda::PropagandaTower,
) -> io::Result<()> {
    xfer.xfer_unsigned_int(&mut t.last_scan_frame)?;
    let mut count = u16::try_from(t.inside.len()).map_err(|_| invalid("a long inside list"))?;
    xfer.xfer_unsigned_short(&mut count)?;
    if xfer.mode() == XferMode::Load {
        t.inside = vec![INVALID_ID; usize::from(count)];
    }
    for id in &mut t.inside {
        xfer.xfer_object_id(id)?;
    }
    Ok(())
}

/// A template held as an index, by name: an empty name for none. A load
/// keeps the held index when it names the same template.
fn xfer_template(
    xfer: &mut dyn Xfer,
    template: &mut Option<usize>,
    things: &oxide_hour_data::thing::ThingFactory,
    class: &str,
) -> io::Result<()> {
    let mut name = template
        .map(|t| things.templates[t].name.clone())
        .unwrap_or_default();
    xfer.xfer_ascii_string(&mut name)?;
    if xfer.mode() == XferMode::Load {
        if name.is_empty() {
            *template = None;
        } else if template.is_none_or(|t| things.templates[t].name != name) {
            *template = Some(things.find_index(&name).ok_or_else(|| {
                invalid(format!(
                    "{class}::xfer - Unable to find template '{}'",
                    String::from_utf8_lossy(&name)
                ))
            })?);
        }
    }
    Ok(())
}

/// `RebuildHoleBehavior::xfer` version 2 (`RebuildHoleBehavior.cpp:406`):
/// the update module, the worker, the reconstruction, from version 2 the
/// spawner, the worker wait counter, then the worker's and the rebuild's
/// template names.
fn rebuild_hole(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let v = version(xfer, 2)?;
    update_module(xfer, args)?;
    let things = args.ctx.things;
    let ModuleState::RebuildHole(r) = args.state() else {
        return Err(wrong_state("RebuildHoleBehavior"));
    };
    xfer.xfer_object_id(&mut r.worker_id)?;
    xfer.xfer_object_id(&mut r.reconstructing_id)?;
    if v >= 2 {
        xfer.xfer_object_id(&mut r.spawner_id)?;
    }
    xfer.xfer_unsigned_int(&mut r.worker_wait_counter)?;
    xfer_template(xfer, &mut r.worker_template, things, "RebuildHoleBehavior")?;
    xfer_template(xfer, &mut r.rebuild_template, things, "RebuildHoleBehavior")
}

/// `SlowDeathBehavior::xfer` version 1 (`SlowDeathBehavior.cpp:547`): the
/// update module, the sink, midpoint and destruction frames, the
/// accelerated time scale and the flags. The port takes the level of
/// detail's slow death scale as 1, so the time scale is always 1.
pub(super) fn slow_death_behavior(
    xfer: &mut dyn Xfer,
    args: &mut ModuleXferArgs<'_, '_>,
) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let s = slow_death_state(args)?;
    slow_death_fields(xfer, s)
}

fn slow_death_state<'a>(
    args: &'a mut ModuleXferArgs<'_, '_>,
) -> io::Result<&'a mut crate::slow_death::SlowDeathState> {
    match args.state() {
        ModuleState::SlowDeath(s) => Ok(s),
        _ => Err(wrong_state("SlowDeathBehavior")),
    }
}

fn slow_death_fields(
    xfer: &mut dyn Xfer,
    s: &mut crate::slow_death::SlowDeathState,
) -> io::Result<()> {
    xfer.xfer_unsigned_int(&mut s.sink_frame)?;
    xfer.xfer_unsigned_int(&mut s.midpoint_frame)?;
    xfer.xfer_unsigned_int(&mut s.destruction_frame)?;
    let mut accelerated_time_scale = 1.0f32;
    xfer.xfer_real(&mut accelerated_time_scale)?;
    xfer.xfer_unsigned_int(&mut s.flags)
}

/// `SlowDeathBehavior` itself: its version, then the base.
fn slow_death(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    slow_death_behavior(xfer, args)
}

/// `BattleBusSlowDeathBehavior::xfer` version 1
/// (`BattleBusSlowDeathBehavior.cpp:296`): the slow death, `m_isRealDeath`,
/// `m_isInFirstDeath`, `m_groundCheckFrame` and `m_penaltyDeathFrame`.
fn battle_bus_slow_death(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    slow_death_behavior(xfer, args)?;
    let b = &mut slow_death_state(args)?.battle_bus;
    xfer.xfer_bool(&mut b.is_real_death)?;
    xfer.xfer_bool(&mut b.is_in_first_death)?;
    xfer.xfer_unsigned_int(&mut b.ground_check_frame)?;
    xfer.xfer_unsigned_int(&mut b.penalty_death_frame)
}

/// `HelicopterSlowDeathBehavior::xfer` version 1
/// (`Update/HelicopterSlowDeathUpdate.cpp:520`): the slow death, then the
/// orbit direction, forward angle and speed, the self spin, its direction
/// and last update, and the blade fly-off and hit-ground frames.
fn helicopter_slow_death(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    slow_death_behavior(xfer, args)?;
    let h = &mut slow_death_state(args)?.helicopter;
    xfer.xfer_int(&mut h.orbit_direction)?;
    xfer.xfer_real(&mut h.forward_angle)?;
    xfer.xfer_real(&mut h.forward_speed)?;
    xfer.xfer_real(&mut h.self_spin)?;
    xfer.xfer_bool(&mut h.self_spin_towards_max)?;
    xfer.xfer_unsigned_int(&mut h.last_self_spin_update_frame)?;
    xfer.xfer_unsigned_int(&mut h.blade_fly_off_frame)?;
    xfer.xfer_unsigned_int(&mut h.hit_ground_frame)
}

/// `JetSlowDeathBehavior::xfer` version 1 (`JetSlowDeathBehavior.cpp:362`):
/// the slow death, `m_timerDeathFrame`, `m_timerOnGroundFrame` and
/// `m_rollRate`.
fn jet_slow_death(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    slow_death_behavior(xfer, args)?;
    let j = &mut slow_death_state(args)?.jet;
    xfer.xfer_unsigned_int(&mut j.timer_death_frame)?;
    xfer.xfer_unsigned_int(&mut j.timer_on_ground_frame)?;
    xfer.xfer_real(&mut j.roll_rate)
}

/// `NeutronMissileSlowDeathBehavior::xfer` version 1
/// (`Update/NeutronMissileSlowDeathUpdate.cpp:480`): the slow death,
/// `m_activationFrame`, `MAX_NEUTRON_BLASTS` as a byte, the completed
/// blasts, the completed scorch blasts and `m_scorchPlaced`.
fn neutron_missile_slow_death(
    xfer: &mut dyn Xfer,
    args: &mut ModuleXferArgs<'_, '_>,
) -> io::Result<()> {
    version(xfer, 1)?;
    slow_death_behavior(xfer, args)?;
    let n = &mut slow_death_state(args)?.neutron_missile;
    xfer.xfer_unsigned_int(&mut n.activation_frame)?;
    let mut max = n.completed_blasts.len() as u8;
    xfer.xfer_unsigned_byte(&mut max)?;
    if usize::from(max) != n.completed_blasts.len() {
        return Err(invalid(
            "NeutronMissileSlowDeathBehavior::xfer - Size of MAX_NEUTRON_BLASTS has changed",
        ));
    }
    for done in n
        .completed_blasts
        .iter_mut()
        .chain(n.completed_scorch_blasts.iter_mut())
    {
        xfer.xfer_bool(done)?;
    }
    xfer.xfer_bool(&mut n.scorch_placed)
}

/// `SpawnBehavior::xfer` version 2 (`SpawnBehavior.cpp:1082`): the behavior
/// module (not the update module it derives from), from version 2
/// `m_initialBurstTimesInited`, the spawn template's name, the one-shot
/// countdown, the frames to wait, `m_firstBatchCount` (always 0), the
/// replacement times, the spawn IDs, `m_active`, `m_aggregateHealth` (the
/// data's), the spawn count and the self-tasking spawn count.
///
/// `m_spawnTemplate` is the template `createSpawn` last made, the first
/// name's before any; the port keeps the next name's index instead, from
/// which it is worked out (a reclaimed orphan aside, which does not
/// advance the names). A load ignores it, as `createSpawn` sets it before
/// use.
fn spawn(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let v = version(xfer, 2)?;
    behavior_module(xfer)?;
    let data = match crate::upgrade::module_data(args.list, args.ctx, args.object, args.module) {
        Some(ModuleData::SpawnBehavior(d)) => d,
        _ => return Err(invalid("a SpawnBehavior without its data")),
    };
    let ModuleState::Spawn(s) = args.state() else {
        return Err(wrong_state("SpawnBehavior"));
    };
    spawn_fields(xfer, v, s, data)
}

fn spawn_fields(
    xfer: &mut dyn Xfer,
    v: u8,
    s: &mut crate::spawn::Spawn,
    data: &oxide_hour_data::module::SpawnBehaviorModuleData,
) -> io::Result<()> {
    if v >= 2 {
        xfer.xfer_bool(&mut s.initial_burst_times_inited)?;
    }
    let names = &data.spawn_template_names;
    let last = if s.spawn_count == crate::spawn::NONE_SPAWNED_YET || names.is_empty() {
        0
    } else {
        (s.template_index + names.len() - 1) % names.len()
    };
    let mut name = names.get(last).cloned().unwrap_or_default();
    xfer.xfer_ascii_string(&mut name)?;
    xfer.xfer_int(&mut s.one_shot_countdown)?;
    xfer.xfer_int(&mut s.frames_to_wait)?;
    let mut first_batch_count = 0;
    xfer.xfer_int(&mut first_batch_count)?;
    if xfer.mode() == XferMode::Load {
        s.replacement_times.clear();
        s.spawn_ids.clear();
    }
    xfer.xfer_stl_int_list(&mut s.replacement_times)?;
    xfer.xfer_stl_object_id_list(&mut s.spawn_ids)?;
    xfer.xfer_bool(&mut s.active)?;
    let mut aggregate_health = data.aggregate_health;
    xfer.xfer_bool(&mut aggregate_health)?;
    let mut spawn_count = s.spawn_count as i32;
    xfer.xfer_int(&mut spawn_count)?;
    s.spawn_count = spawn_count as u32;
    xfer.xfer_unsigned_int(&mut s.self_tasking_spawn_count)
}

/// What retail's layout leaves out: the update module's schedule (its
/// `xfer` skips `UpdateModule::xfer`), the next name's index
/// (`m_templateNameIterator`), `m_initialBurstCountdown` and the exit path
/// the port keeps for a contain without state of its own.
fn spawn_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    if args.module().update.is_some() {
        update_module(xfer, args)?;
    }
    let ModuleState::Spawn(s) = args.state() else {
        return Err(wrong_state("SpawnBehavior"));
    };
    spawn_extra_fields(xfer, s)
}

fn spawn_extra_fields(xfer: &mut dyn Xfer, s: &mut crate::spawn::Spawn) -> io::Result<()> {
    let mut index = u32::try_from(s.template_index).map_err(|_| invalid("a name index"))?;
    xfer.xfer_unsigned_int(&mut index)?;
    s.template_index = index as usize;
    xfer.xfer_int(&mut s.initial_burst_countdown)?;
    xfer.xfer_int(&mut s.contain_which_exit_path)
}

/// `SupplyWarehouseCripplingBehavior::xfer` version 1
/// (`SupplyWarehouseCripplingBehavior.cpp:156`): the update module,
/// `m_healingSupressedUntilFrame` and `m_nextHealingFrame`. The port does
/// not run its damage and healing; it writes the constructor's 0s, and a
/// load ignores them.
fn supply_warehouse_crippling(
    xfer: &mut dyn Xfer,
    args: &mut ModuleXferArgs<'_, '_>,
) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    xfer.xfer_unsigned_int(&mut 0)?;
    xfer.xfer_unsigned_int(&mut 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxide_hour_core::xfer::{XferLoad, XferSave};
    use std::io::Cursor;

    /// Saves with `save`, then loads the bytes into `into` with `load`,
    /// and checks every byte was read.
    fn round_trip<T>(
        from: &mut T,
        into: &mut T,
        f: impl Fn(&mut dyn Xfer, &mut T) -> io::Result<()>,
    ) {
        let mut save = XferSave::new(Cursor::new(Vec::new()));
        f(&mut save, from).unwrap();
        let bytes = save.into_inner().into_inner();
        let len = bytes.len() as u64;
        let mut load = XferLoad::new(Cursor::new(bytes));
        f(&mut load, into).unwrap();
        assert_eq!(load.into_inner().position(), len);
    }

    #[test]
    fn bridge_round_trips() {
        let mut from = ([1, 2, 3, 4], 77u32);
        let mut into = ([0; 4], 0u32);
        round_trip(&mut from, &mut into, |x, s| {
            bridge_fields(x, &mut s.0, &mut s.1)
        });
        assert_eq!(from, into);
    }

    #[test]
    fn dumb_projectile_extras_round_trip() {
        let mut from = crate::projectile::DumbProjectile {
            flight_path: vec![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]],
            current_flight_path_step: 1,
            extra_bonus_flags: 9,
            has_detonated: true,
            ..Default::default()
        };
        let mut into = crate::projectile::DumbProjectile::default();
        round_trip(&mut from, &mut into, dumb_projectile_extra_fields);
        assert_eq!(from, into);
    }

    #[test]
    fn generate_minefield_round_trips() {
        let mut from = crate::minefield::GenerateMinefield {
            target: [1.0, 2.0, 3.0],
            generated: true,
            has_target: true,
            upgraded: true,
            mine_list: vec![5, 6, 7],
        };
        let mut into = crate::minefield::GenerateMinefield::default();
        round_trip(&mut from, &mut into, generate_minefield_fields);
        assert_eq!(from, into);
    }

    #[test]
    fn minefield_round_trips() {
        let mut from = crate::minefield::Minefield {
            next_death_check_frame: 3,
            scoot_frames_left: 4,
            scoot_vel: [1.0, 2.0, 3.0],
            scoot_accel: [4.0, 5.0, 6.0],
            ignore_damage: true,
            regenerates: true,
            draining: true,
            virtual_mines_remaining: 8,
            immunes: [(1, 2), (3, 4), (5, 6)],
            detonators: vec![(9, [1.0, 1.0, 1.0])],
        };
        let mut into = crate::minefield::Minefield {
            next_death_check_frame: 0,
            scoot_frames_left: 0,
            scoot_vel: [0.0; 3],
            scoot_accel: [0.0; 3],
            ignore_damage: false,
            regenerates: false,
            draining: false,
            virtual_mines_remaining: 0,
            immunes: [(0, 0); 3],
            detonators: vec![(1, [0.0; 3]), (2, [0.0; 3])],
        };
        round_trip(&mut from, &mut into, |x, m| {
            minefield_fields(x, m)?;
            minefield_extra_fields(x, m)
        });
        assert_eq!(from, into);
    }

    #[test]
    fn parking_place_round_trips() {
        let space = |id, reserved| crate::module::ParkingSpace {
            hangar_start: [0.0; 3],
            hangar_start_orient: 0.0,
            location: [0.0; 3],
            orientation: 0.0,
            prep: [0.0; 3],
            runway: 0,
            door: 0,
            object_in_space: id,
            reserved_for_exit: reserved,
        };
        let runway = |a, b, w| crate::module::ParkingRunway {
            start: [0.0; 3],
            end: [0.0; 3],
            in_use_by: a,
            next_in_line_for_takeoff: b,
            was_in_line: w,
        };
        let mut from = (
            ParkingPlace {
                got_info: true,
                spaces: vec![space(4, true), space(5, false)],
                runways: vec![runway(6, 7, true)],
                healing: vec![8, 9],
                next_heal_frame: 123,
            },
            Some([1.0, 2.0, 3.0]),
        );
        let mut into = (
            ParkingPlace {
                got_info: true,
                spaces: vec![space(0, false), space(0, false)],
                runways: vec![runway(0, 0, false)],
                healing: vec![1],
                next_heal_frame: 0,
            },
            None,
        );
        round_trip(&mut from, &mut into, |x, (p, r)| {
            parking_place_fields(x, 3, p, r)
        });
        assert_eq!(from, into);
    }

    #[test]
    fn poisoned_round_trips() {
        let mut from = crate::poison::PoisonedState {
            damage_frame: 1,
            overall_stop_frame: 2,
            damage_amount: 3.5,
            death_type: 4,
        };
        let mut into = crate::poison::PoisonedState::default();
        round_trip(&mut from, &mut into, |x, p| poisoned_fields(x, 2, p));
        assert_eq!(from, into);
    }

    #[test]
    fn propaganda_tower_round_trips() {
        let mut from = crate::propaganda::PropagandaTower {
            last_scan_frame: 5,
            inside: vec![3, 1, 2],
        };
        let mut into = crate::propaganda::PropagandaTower {
            last_scan_frame: 0,
            inside: vec![9],
        };
        round_trip(&mut from, &mut into, propaganda_tower_fields);
        assert_eq!(from, into);
    }

    #[test]
    fn slow_death_round_trips() {
        let mut from = crate::slow_death::SlowDeathState {
            flags: 5,
            sink_frame: 1,
            midpoint_frame: 2,
            destruction_frame: 3,
            ..Default::default()
        };
        let mut into = crate::slow_death::SlowDeathState::default();
        round_trip(&mut from, &mut into, slow_death_fields);
        assert_eq!(from, into);
    }

    #[test]
    fn spawn_round_trips() {
        let data = oxide_hour_data::module::SpawnBehaviorModuleData {
            spawn_template_names: vec![b"A".to_vec(), b"B".to_vec()],
            ..Default::default()
        };
        let mut from = crate::spawn::Spawn::new(&data);
        from.frames_to_wait = 3;
        from.one_shot_countdown = 2;
        from.active = false;
        from.replacement_times = vec![10, 20];
        from.initial_burst_countdown = 1;
        from.initial_burst_times_inited = true;
        from.spawn_count = 2;
        from.template_index = 1;
        from.spawn_ids = vec![7, 8];
        from.self_tasking_spawn_count = 1;
        from.contain_which_exit_path = 4;
        let mut into = crate::spawn::Spawn::new(&data);
        into.spawn_ids = vec![1];
        round_trip(&mut from, &mut into, |x, s| {
            spawn_fields(x, 2, s, &data)?;
            spawn_extra_fields(x, s)
        });
        assert_eq!(from, into);
    }
}
