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
//!
//! When a [`CrcDebug`] sink is present, this also emits the community
//! build's `-LogObjectCRCs` text: the object header and field values
//! (`reference/community-Object.cpp:3975-4085`) and each weapon's state
//! (`reference/community-Weapon.cpp:3255-3450`).
use crate::art::orientation_rotation;
use crate::body;
use crate::capture::UNDETECTED_DEFECTOR;
use crate::logic_crc::{format_real_g, CrcDebug, ObjectCrcHeader};
use crate::object::{Object, ObjectList};
use crate::weapon::Weapon;
use oxide_hour_data::weapon::WeaponStore;
use oxide_hour_formats::ini::XferCrc;
use std::f32::consts::PI;

/// `WEAPONSLOT_COUNT`: primary, secondary and tertiary.
const WEAPONSLOT_COUNT: usize = 3;

/// `Object::crc`: one private-status byte, the transform, the identity,
/// upgrades, experience tracker, health, weapon bonus, damage scalar and
/// each weapon, in the original's order (`reference/ea-Object.cpp:3904-4016`).
pub fn crc_object(o: &Object, weapons: &WeaponStore, crc: &mut XferCrc) {
    crc_object_with_debug(o, weapons, crc, None, None);
}

/// [`crc_object`] with the community build's object and weapon log lines.
///
/// `header` supplies the template name, controlling player and team the
/// original reads from its stores; without it the header prints empty
/// placeholders but the hashed bytes are unchanged.
pub fn crc_object_with_debug(
    o: &Object,
    weapons: &WeaponStore,
    crc: &mut XferCrc,
    header: Option<&ObjectCrcHeader>,
    mut debug: Option<&mut CrcDebug>,
) {
    // The per-frame oracle (`tools/retail_per_frame_crc.sh`) also logs each
    // object's matrix; OXIDE_HOUR_CRC_TRANSFORMS adds the same line here.
    if let Some(debug) = debug.as_deref_mut() {
        if let Some(mode) = oxide_hour_core::env::var_os("OXIDE_HOUR_CRC_TRANSFORMS") {
            let mut bytes = transform_bytes(o);
            // `vel`, as generalszh-or16-vel.exe logs it: the first three
            // dwords are the physics velocity when the object has physics.
            if mode == "vel" {
                let vel = o.modules.iter().find_map(|m| match &m.state {
                    crate::module::ModuleState::Physics(p) => Some(p.vel),
                    _ => None,
                });
                if let Some(vel) = vel {
                    for (k, v) in vel.iter().enumerate() {
                        bytes[k * 4..k * 4 + 4].copy_from_slice(&v.to_le_bytes());
                    }
                }
            }
            let rows: Vec<String> = bytes
                .chunks(16)
                .map(|row| {
                    row.chunks(4)
                        .map(|f| format!("{:08X}", u32::from_le_bytes([f[0], f[1], f[2], f[3]])))
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect();
            debug.log(format!("transform of {}: {}", o.id, rows.join(" | ")));
        }
    }
    let mut line = debug.is_some().then(|| object_line_start(o, header));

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
    if let Some(line) = line.as_mut() {
        line.push_str(&format!("m_privateStatus: {private_status:X}, "));
    }

    // getTransformMatrix(), sizeof(Matrix3D) = 12 floats, row-major
    // (reference/ea-Object.cpp:3913).
    let transform = transform_bytes(o);
    crc.xfer(&transform);
    if let Some(line) = line.as_mut() {
        let mut transform_crc = XferCrc::new();
        transform_crc.xfer(&transform);
        line.push_str(&format!(
            "getTransformMatrix(): {:08X}, ",
            transform_crc.crc()
        ));
    }

    crc.xfer(&o.id.to_le_bytes());
    if let Some(line) = line.as_mut() {
        line.push_str(&format!("m_id: {}, ", o.id));
    }
    // Object::crc transfers sizeof(Int64), not the whole 128-bit mask
    // (reference/ea-Object.cpp:3954).
    crc.xfer(&(o.upgrades_completed as u64).to_le_bytes());
    if let Some(line) = line.as_mut() {
        line.push_str(&format!(
            "m_objectUpgradesCompleted: {:X}, ",
            o.upgrades_completed as u64
        ));
    }

    // ExperienceTracker::crc: m_currentExperience then
    // sizeof(VeterancyLevel) (reference/ea-ExperienceTracker.cpp:234-241).
    crc.xfer(&o.experience.to_le_bytes());
    crc.xfer(&(o.veterancy_level as i32).to_le_bytes());
    if let Some(line) = line.as_mut() {
        let mut experience_crc = XferCrc::new();
        experience_crc.xfer(&o.experience.to_le_bytes());
        experience_crc.xfer(&(o.veterancy_level as i32).to_le_bytes());
        line.push_str(&format!(
            "m_experienceTracker: {:08X}, ",
            experience_crc.crc()
        ));
    }

    let health = body::health(o);
    crc.xfer(&health.to_bits().to_le_bytes());
    if let Some(line) = line.as_mut() {
        line.push_str(&format!(
            "health: {}/{:08X}, ",
            format_real_g(health),
            health.to_bits()
        ));
    }

    crc.xfer(&o.weapon_bonus_condition.to_le_bytes());
    if let Some(line) = line.as_mut() {
        line.push_str(&format!(
            "m_weaponBonusCondition: {:08X}, ",
            o.weapon_bonus_condition
        ));
    }

    // BodyModule::getDamageScalar (reference/ea-BodyModule.h:280-305).
    let scalar = body::damage_scalar(o);
    crc.xfer(&scalar.to_bits().to_le_bytes());
    if let Some(line) = line.as_mut() {
        line.push_str(&format!(
            "damage scalar: {}/{:08X}",
            format_real_g(scalar),
            scalar.to_bits()
        ));
    }

    if let (Some(debug), Some(line)) = (debug.as_mut(), line) {
        debug.log(line);
    }

    for slot in 0..WEAPONSLOT_COUNT {
        if let Some(weapon) = &o.weapon_set.weapons[slot] {
            crc_weapon_with_debug(weapon, slot, weapons, crc, debug.as_deref_mut());
        }
    }
}

/// `GameLogic::getCRC`'s object prefix: the marker, then each live object
/// newest first (`reference/ea-GameLogic.cpp:4054-4059`), as
/// [`ObjectList::iter_list`] walks them.
pub fn crc_object_list(list: &ObjectList, weapons: &WeaponStore, crc: &mut XferCrc) {
    crc_object_list_with_debug(list, weapons, crc, None);
}

/// [`crc_object_list`] with the community build's object log lines.
pub fn crc_object_list_with_debug(
    list: &ObjectList,
    weapons: &WeaponStore,
    crc: &mut XferCrc,
    mut debug: Option<&mut CrcDebug>,
) {
    crc_ascii(crc, b"MARKER:Objects");
    for object in list.iter_list() {
        let header = debug
            .as_deref()
            .and_then(|debug| debug.object_headers.get(&object.id))
            .cloned();
        crc_object_with_debug(object, weapons, crc, header.as_ref(), debug.as_deref_mut());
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

fn object_line_start(o: &Object, header: Option<&ObjectCrcHeader>) -> String {
    match header {
        Some(header) => format!(
            "CRC of Object {} ({}), owned by player {}, team: {}, ",
            o.id,
            String::from_utf8_lossy(&header.template_name),
            header.player_index,
            header.team_id
        ),
        None => format!("CRC of Object {} (), owned by player -1, team: -1, ", o.id),
    }
}

/// `Weapon::crc` (`reference/ea-Weapon.cpp:3161-3343`). The weapon status
/// transfer is commented out in retail, so it is absent here too.
///
/// [`crc_weapon`] with the community build's weapon log line.
fn crc_weapon_with_debug(
    w: &Weapon,
    slot: usize,
    weapons: &WeaponStore,
    crc: &mut XferCrc,
    mut debug: Option<&mut CrcDebug>,
) {
    let template = weapons
        .get(w.template)
        .expect("a weapon's template must be in the store");
    let mut line = debug.is_some().then(|| {
        format!(
            "CRC of weapon {}: ",
            String::from_utf8_lossy(&template.name)
        )
    });

    crc_ascii(crc, &template.name);
    crc.xfer(&(slot as i32).to_le_bytes());
    if let Some(line) = line.as_mut() {
        line.push_str(&format!("m_wslot {slot} "));
    }

    crc.xfer(&(w.ammo_in_clip as u32).to_le_bytes());
    if let Some(line) = line.as_mut() {
        line.push_str(&format!("m_ammoInClip {} ", w.ammo_in_clip));
    }
    crc.xfer(&w.when_we_can_fire_again.to_le_bytes());
    if let Some(line) = line.as_mut() {
        line.push_str(&format!(
            "m_whenWeCanFireAgain {} ",
            w.when_we_can_fire_again as i32
        ));
    }
    crc.xfer(&w.pre_attack_finished_frame.to_le_bytes());
    if let Some(line) = line.as_mut() {
        line.push_str(&format!(
            "m_whenPreAttackFinished {} ",
            w.pre_attack_finished_frame as i32
        ));
    }
    crc.xfer(&w.when_last_reload_started.to_le_bytes());
    if let Some(line) = line.as_mut() {
        line.push_str(&format!(
            "m_whenLastReloadStarted {} ",
            w.when_last_reload_started as i32
        ));
    }
    crc.xfer(&w.last_fire_frame.to_le_bytes());
    if let Some(line) = line.as_mut() {
        line.push_str(&format!("m_lastFireFrame {} ", w.last_fire_frame as i32));
    }
    crc.xfer(&w.projectile_stream.to_le_bytes());
    if let Some(line) = line.as_mut() {
        line.push_str(&format!(
            "projectileStreamID {} ",
            w.projectile_stream as i32
        ));
    }
    // m_laserID is defunct; the original transfers INVALID_ID.
    crc.xfer(&crate::object::INVALID_ID.to_le_bytes());
    if let Some(line) = line.as_mut() {
        line.push_str(&format!("laserID {} ", crate::object::INVALID_ID as i32));
    }
    crc.xfer(&w.max_shot_count.to_le_bytes());
    if let Some(line) = line.as_mut() {
        line.push_str(&format!("m_maxShotCount {} ", w.max_shot_count));
    }
    crc.xfer(&(w.cur_barrel as i32).to_le_bytes());
    if let Some(line) = line.as_mut() {
        line.push_str(&format!("m_curBarrel {} ", w.cur_barrel));
    }
    crc.xfer(&w.num_shots_for_cur_barrel.to_le_bytes());
    if let Some(line) = line.as_mut() {
        line.push_str(&format!(
            "m_numShotsForCurBarrel {} ",
            w.num_shots_for_cur_barrel
        ));
    }
    crc.xfer(&(w.scatter_targets_unused.len() as u16).to_le_bytes());
    if let Some(line) = line.as_mut() {
        line.push_str(&format!("scatterCount {} ", w.scatter_targets_unused.len()));
    }
    for target in &w.scatter_targets_unused {
        crc.xfer(&(*target as i32).to_le_bytes());
        if let Some(line) = line.as_mut() {
            line.push_str(&format!("{} ", *target as i32));
        }
    }
    // The constructor's m_pitchLimited test (`reference/ea-Weapon.cpp:1761`).
    let pitch_limited = template.min_target_pitch > -PI || template.max_target_pitch < PI;
    crc.xfer(&[u8::from(pitch_limited)]);
    if let Some(line) = line.as_mut() {
        line.push_str(&format!("m_pitchLimited {} ", u8::from(pitch_limited)));
    }
    // m_leechWeaponRangeActive (`reference/ea-Weapon.cpp:3340-3341`).
    crc.xfer(&[u8::from(w.leech_range_active)]);
    if let Some(line) = line.as_mut() {
        line.push_str(&format!(
            "m_leechWeaponRangeActive {} ",
            u8::from(w.leech_range_active)
        ));
    }

    if let (Some(debug), Some(line)) = (debug.as_mut(), line) {
        debug.log(line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weapon::WeaponStatus;
    use oxide_hour_data::weapon::WeaponTemplate;

    #[test]
    fn weapon_debug_line_matches_the_community_text() {
        let template = WeaponTemplate {
            name: b"Gun".to_vec(),
            name_key: 7,
            min_target_pitch: -1.0,
            max_target_pitch: 1.0,
            ..WeaponTemplate::default()
        };
        let weapons = WeaponStore {
            templates: vec![template],
            ..WeaponStore::default()
        };
        let weapon = Weapon {
            template: 7,
            status: WeaponStatus::ReadyToFire,
            ammo_in_clip: 3,
            when_we_can_fire_again: 0x0102_0304,
            pre_attack_finished_frame: 0x1112_1314,
            when_last_reload_started: 0x2122_2324,
            last_fire_frame: 0x3132_3334,
            projectile_stream: 0x4142_4344,
            max_shot_count: 7,
            cur_barrel: 1,
            num_shots_for_cur_barrel: 2,
            scatter_targets_unused: vec![3, 4],
            leech_range_active: false,
        };
        let mut crc = XferCrc::new();
        let mut debug = CrcDebug::new(100);
        crc_weapon_with_debug(&weapon, 0, &weapons, &mut crc, Some(&mut debug));
        let expected = format!(
            "CRC of weapon Gun: m_wslot 0 m_ammoInClip 3 m_whenWeCanFireAgain {} \
             m_whenPreAttackFinished {} m_whenLastReloadStarted {} m_lastFireFrame {} \
             projectileStreamID {} laserID 0 m_maxShotCount 7 m_curBarrel 1 \
             m_numShotsForCurBarrel 2 scatterCount 2 3 4 m_pitchLimited 1 \
             m_leechWeaponRangeActive 0 ",
            0x0102_0304u32 as i32,
            0x1112_1314u32 as i32,
            0x2122_2324u32 as i32,
            0x3132_3334u32 as i32,
            0x4142_4344u32 as i32,
        );
        assert_eq!(debug.lines, vec![expected]);
    }
}
