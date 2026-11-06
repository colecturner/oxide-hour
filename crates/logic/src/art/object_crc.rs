// Based on EA's Object.cpp, Weapon.cpp, ExperienceTracker.cpp,
// GameLogic.cpp and XferCRC.cpp; see reference/ea-Object.cpp,
// reference/ea-Weapon.cpp and reference/ea-XferCRC.cpp.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Object::crc`'s CRC-mode fields and `GameLogic::getCRC`'s object-list
//! prefix: the state retail hashes into the logic CRC, in that order.
//!
//! `Object::crc` deliberately hashes a different set from `Object::xfer`.
//! The status is only the private byte (`m_privateStatus`), not the public
//! `m_status` mask; the name, team, geometry, producer and builder,
//! script status, disabled fields and containment are save-only and stay
//! out. Weapons hash their template name and firing state, not their
//! status, which retail comments out.
use crate::art::orientation_rotation;
use crate::body;
use crate::capture::UNDETECTED_DEFECTOR;
use crate::object::{Object, ObjectList};
use crate::weapon::Weapon;
use iron_dunes_data::weapon::WeaponStore;
use iron_dunes_formats::ini::XferCrc;
use std::f32::consts::PI;

/// `WEAPONSLOT_COUNT`: primary, secondary and tertiary.
const WEAPONSLOT_COUNT: usize = 3;

/// `Object::crc`: one private-status byte, the transform, the identity,
/// upgrades, experience tracker, health, weapon bonus, damage scalar and
/// each weapon, in the original's order (`reference/ea-Object.cpp:3904-4016`).
pub fn crc_object(o: &Object, weapons: &WeaponStore, crc: &mut XferCrc) {
    // m_privateStatus (`reference/ea-Object.h:686-693`).
    let mut private_status = 0u8;
    if o.effectively_dead {
        private_status |= 1 << 0; // EFFECTIVELY_DEAD
    }
    if o.status & UNDETECTED_DEFECTOR != 0 {
        private_status |= 1 << 1; // UNDETECTED_DEFECTOR
    }
    if o.captured {
        private_status |= 1 << 2; // CAPTURED
    }
    if o.off_map {
        private_status |= 1 << 3; // OFF_MAP
    }
    crc.xfer(&[private_status]);

    // getTransformMatrix(), sizeof(Matrix3D) = 12 floats, row-major
    // (reference/ea-Object.cpp:3913).
    crc.xfer(&transform_bytes(o));

    crc.xfer(&o.id.to_le_bytes());
    // Object::crc transfers sizeof(Int64), not the whole 128-bit mask
    // (reference/ea-Object.cpp:3954).
    crc.xfer(&(o.upgrades_completed as u64).to_le_bytes());

    // ExperienceTracker::crc: m_currentExperience then
    // sizeof(VeterancyLevel) (reference/ea-ExperienceTracker.cpp:234-241).
    crc.xfer(&o.experience.to_le_bytes());
    crc.xfer(&(o.veterancy_level as i32).to_le_bytes());

    crc.xfer(&body::health(o).to_bits().to_le_bytes());
    crc.xfer(&o.weapon_bonus_condition.to_le_bytes());
    // The port does not model BodyModule::m_damageScalar, which retail
    // starts at 1.0 (reference/ea-BodyModule.h:280-305).
    crc.xfer(&1.0f32.to_bits().to_le_bytes());

    for slot in 0..WEAPONSLOT_COUNT {
        if let Some(weapon) = &o.weapon_set.weapons[slot] {
            crc_weapon(weapon, slot, weapons, crc);
        }
    }
}

/// `GameLogic::getCRC`'s object prefix: the marker, then each live object
/// newest first (`reference/ea-GameLogic.cpp:4054-4059`), as
/// [`ObjectList::iter_list`] walks them.
pub fn crc_object_list(list: &ObjectList, weapons: &WeaponStore, crc: &mut XferCrc) {
    crc_ascii(crc, b"MARKER:Objects");
    for object in list.iter_list() {
        crc_object(object, weapons, crc);
    }
}

/// `Xfer::xferAsciiString` for the light `XferCRC` used by the stored logic
/// CRC: only the string bytes, with no length header. `XferCRC` does not
/// override the base transfer, and `GameLogic::getCRC` only selects the
/// length-prefixed `XferDeepCRC` when it is given a filename
/// (`reference/ea-GameLogic.cpp:4022-4048`).
fn crc_ascii(crc: &mut XferCrc, value: &[u8]) {
    crc.xfer(value);
}

/// The 48 bytes of `getTransformMatrix`: the object's rotation (set whole
/// or `Thing::setOrientation`'s) and position, row-major, as
/// [`crate::art::object_transform`] builds it (`crates/logic/src/art.rs:1212-1240`).
fn transform_bytes(o: &Object) -> [u8; 48] {
    let r = o
        .rotation
        .unwrap_or_else(|| orientation_rotation(o.orientation));
    let p = o.position;
    let matrix = [
        [r[0][0], r[0][1], r[0][2], p[0]],
        [r[1][0], r[1][1], r[1][2], p[1]],
        [r[2][0], r[2][1], r[2][2], p[2]],
    ];
    let mut bytes = [0u8; 48];
    for (i, value) in matrix.iter().flatten().enumerate() {
        bytes[i * 4..i * 4 + 4].copy_from_slice(&value.to_bits().to_le_bytes());
    }
    bytes
}

/// `Weapon::crc` (`reference/ea-Weapon.cpp:3161-3343`). The weapon status
/// transfer is commented out in retail, so it is absent here too.
fn crc_weapon(w: &Weapon, slot: usize, weapons: &WeaponStore, crc: &mut XferCrc) {
    let template = weapons
        .get(w.template)
        .expect("a weapon's template must be in the store");
    crc_ascii(crc, &template.name);
    crc.xfer(&(slot as i32).to_le_bytes());
    crc.xfer(&(w.ammo_in_clip as u32).to_le_bytes());
    crc.xfer(&w.when_we_can_fire_again.to_le_bytes());
    crc.xfer(&w.pre_attack_finished_frame.to_le_bytes());
    crc.xfer(&w.when_last_reload_started.to_le_bytes());
    crc.xfer(&w.last_fire_frame.to_le_bytes());
    crc.xfer(&w.projectile_stream.to_le_bytes());
    // m_laserID is defunct; the original transfers INVALID_ID.
    crc.xfer(&crate::object::INVALID_ID.to_le_bytes());
    crc.xfer(&w.max_shot_count.to_le_bytes());
    crc.xfer(&(w.cur_barrel as i32).to_le_bytes());
    crc.xfer(&w.num_shots_for_cur_barrel.to_le_bytes());
    crc.xfer(&(w.scatter_targets_unused.len() as u16).to_le_bytes());
    for target in &w.scatter_targets_unused {
        crc.xfer(&(*target as i32).to_le_bytes());
    }
    // The constructor's m_pitchLimited test (`reference/ea-Weapon.cpp:1761`).
    let pitch_limited = template.min_target_pitch > -PI || template.max_target_pitch < PI;
    crc.xfer(&[u8::from(pitch_limited)]);
    // m_leechWeaponRangeActive is not modelled; a leech-range weapon is
    // rejected before it can fire (`crates/logic/src/weapon.rs:423`).
    crc.xfer(&[0]);
}
