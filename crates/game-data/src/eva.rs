// Based on EA's Eva.cpp and .h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `EvaEvent` blocks.
use crate::fields::parse_duration_unsigned_int;
use iron_dunes_formats::ini::{FieldParser, Ini, IniResult, SEPS};

/// `TheEvaMessageNames`, indexed by `EvaMessage`, without the
/// `EVA_INVALID` after `EVA_COUNT` that `nameToMessage` never matches.
pub const EVA_MESSAGE_NAMES: [&str; 53] = [
    "LOWPOWER",
    "INSUFFICIENTFUNDS",
    "SUPERWEAPONDETECTED_OWN_PARTICLECANNON",
    "SUPERWEAPONDETECTED_OWN_NUKE",
    "SUPERWEAPONDETECTED_OWN_SCUDSTORM",
    "SUPERWEAPONDETECTED_ALLY_PARTICLECANNON",
    "SUPERWEAPONDETECTED_ALLY_NUKE",
    "SUPERWEAPONDETECTED_ALLY_SCUDSTORM",
    "SUPERWEAPONDETECTED_ENEMY_PARTICLECANNON",
    "SUPERWEAPONDETECTED_ENEMY_NUKE",
    "SUPERWEAPONDETECTED_ENEMY_SCUDSTORM",
    "SUPERWEAPONLAUNCHED_OWN_PARTICLECANNON",
    "SUPERWEAPONLAUNCHED_OWN_NUKE",
    "SUPERWEAPONLAUNCHED_OWN_SCUDSTORM",
    "SUPERWEAPONLAUNCHED_ALLY_PARTICLECANNON",
    "SUPERWEAPONLAUNCHED_ALLY_NUKE",
    "SUPERWEAPONLAUNCHED_ALLY_SCUDSTORM",
    "SUPERWEAPONLAUNCHED_ENEMY_PARTICLECANNON",
    "SUPERWEAPONLAUNCHED_ENEMY_NUKE",
    "SUPERWEAPONLAUNCHED_ENEMY_SCUDSTORM",
    "SUPERWEAPONREADY_OWN_PARTICLECANNON",
    "SUPERWEAPONREADY_OWN_NUKE",
    "SUPERWEAPONREADY_OWN_SCUDSTORM",
    "SUPERWEAPONREADY_ALLY_PARTICLECANNON",
    "SUPERWEAPONREADY_ALLY_NUKE",
    "SUPERWEAPONREADY_ALLY_SCUDSTORM",
    "SUPERWEAPONREADY_ENEMY_PARTICLECANNON",
    "SUPERWEAPONREADY_ENEMY_NUKE",
    "SUPERWEAPONREADY_ENEMY_SCUDSTORM",
    "BUILDINGLOST",
    "BASEUNDERATTACK",
    "ALLYUNDERATTACK",
    "BEACONDETECTED",
    "ENEMYBLACKLOTUSDETECTED",
    "ENEMYJARMENKELLDETECTED",
    "ENEMYCOLONELBURTONDETECTED",
    "OWNBLACKLOTUSDETECTED",
    "OWNJARMENKELLDETECTED",
    "OWNCOLONELBURTONDETECTED",
    "UNITLOST",
    "GENERALLEVELUP",
    "VEHICLESTOLEN",
    "BUILDINGSTOLEN",
    "CASHSTOLEN",
    "UPGRADECOMPLETE",
    "BUILDINGBEINGSTOLEN",
    "BUILDINGSABOTAGED",
    "SUPERWEAPONLAUNCHED_OWN_GPS_SCRAMBLER",
    "SUPERWEAPONLAUNCHED_ALLY_GPS_SCRAMBLER",
    "SUPERWEAPONLAUNCHED_ENEMY_GPS_SCRAMBLER",
    "SUPERWEAPONLAUNCHED_OWN_SNEAK_ATTACK",
    "SUPERWEAPONLAUNCHED_ALLY_SNEAK_ATTACK",
    "SUPERWEAPONLAUNCHED_ENEMY_SNEAK_ATTACK",
];

/// `EvaSideSounds`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EvaSideSounds {
    pub side: Vec<u8>,
    pub sound_names: Vec<Vec<u8>>,
}

/// `EvaCheckInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct EvaCheckInfo {
    /// An index into [`EVA_MESSAGE_NAMES`], or `None` for `EVA_Invalid`.
    pub message: Option<usize>,
    pub frames_between_checks: u32,
    pub frames_to_expire: u32,
    pub priority: u32,
    pub side_sounds: Vec<EvaSideSounds>,
}

/// `Eva::nameToMessage`: without case; an unknown name is `EVA_Invalid`.
pub fn name_to_message(name: &[u8]) -> Option<usize> {
    EVA_MESSAGE_NAMES
        .iter()
        .position(|n| n.as_bytes().eq_ignore_ascii_case(name))
}

/// `Eva`'s check infos, in the order they were defined.
#[derive(Debug, Clone, Default)]
pub struct Eva {
    pub check_infos: Vec<EvaCheckInfo>,
}

impl Eva {
    /// `Eva::getEvaCheckInfo`.
    pub fn check_info(&self, name: &[u8]) -> Option<&EvaCheckInfo> {
        let message = name_to_message(name);
        self.check_infos.iter().find(|c| c.message == message)
    }
}

fn side(ini: &mut Ini<'_>, sounds: &mut EvaSideSounds) -> IniResult<()> {
    sounds.side = ini.ascii_string();
    Ok(())
}

/// `INI::parseSoundsList`.
fn sound_names(ini: &mut Ini<'_>, sounds: &mut EvaSideSounds) -> IniResult<()> {
    sounds.sound_names.clear();
    while let Some(token) = ini.token_or_none(b" \t,=") {
        sounds.sound_names.push(token.to_vec());
    }
    Ok(())
}

/// `parseSideSoundsList`: a block added to the list.
fn side_sounds(ini: &mut Ini<'_>, info: &mut EvaCheckInfo) -> IniResult<()> {
    let mut sounds = EvaSideSounds::default();
    let fields: &[(&[u8], FieldParser<EvaSideSounds>)] =
        &[(b"Side", side), (b"Sounds", sound_names)];
    ini.init_from_ini(&mut sounds, fields)?;
    info.side_sounds.push(sounds);
    Ok(())
}

fn priority(ini: &mut Ini<'_>, info: &mut EvaCheckInfo) -> IniResult<()> {
    info.priority = ini.parse_unsigned_int()?;
    Ok(())
}

fn between_checks(ini: &mut Ini<'_>, info: &mut EvaCheckInfo) -> IniResult<()> {
    info.frames_between_checks = parse_duration_unsigned_int(ini)?;
    Ok(())
}

fn expiration(ini: &mut Ini<'_>, info: &mut EvaCheckInfo) -> IniResult<()> {
    info.frames_to_expire = parse_duration_unsigned_int(ini)?;
    Ok(())
}

/// `INI::parseEvaEvent`: `EvaEvent <message>`. `newEvaCheckInfo` makes
/// one only for a message not yet defined (an unknown name being the
/// message `EVA_Invalid`); otherwise nothing is read, leaving the block's
/// lines to be read as blocks. A new one starts at priority 1, 900 frames
/// between checks and 150 to expire.
pub fn parse_eva_event(ini: &mut Ini<'_>, eva: &mut Eva) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let message = name_to_message(&name);
    if eva.check_infos.iter().any(|c| c.message == message) {
        return Ok(());
    }
    eva.check_infos.push(EvaCheckInfo {
        message,
        frames_between_checks: 900,
        frames_to_expire: 150,
        priority: 1,
        side_sounds: Vec::new(),
    });
    let info = eva.check_infos.last_mut().unwrap();
    let fields: &[(&[u8], FieldParser<EvaCheckInfo>)] = &[
        (b"Priority", priority),
        (b"TimeBetweenChecksMS", between_checks),
        (b"ExpirationTimeMS", expiration),
        (b"SideSounds", side_sounds),
    ];
    ini.init_from_ini(info, fields)
}
