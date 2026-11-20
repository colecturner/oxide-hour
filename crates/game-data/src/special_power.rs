// Based on EA's SpecialPower.cpp, SpecialPower.h, SpecialPowerType.h and
// AcademyStats.cpp; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `SpecialPowerTemplate` and `SpecialPowerStore`: superweapons and unit
//! abilities, read from `SpecialPower` blocks.
use crate::fields::{parse_audio_event_rts, parse_duration_unsigned_int, LOGICFRAMES_PER_SECOND};
use crate::science::{scan_science, ScienceStore, ScienceType, SCIENCE_INVALID};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_formats::ini::{FieldParser, Ini, IniErrorKind, IniResult, LoadType, SEPS};

/// `SpecialPowerMaskType::s_bitNameList`, which `Enum` indexes.
/// `ALLOW_DEMORALIZE` is not defined in either tree.
pub const SPECIAL_POWER_NAMES: [&str; 67] = [
    "SPECIAL_INVALID",
    "SPECIAL_DAISY_CUTTER",
    "SPECIAL_PARADROP_AMERICA",
    "SPECIAL_CARPET_BOMB",
    "SPECIAL_CLUSTER_MINES",
    "SPECIAL_EMP_PULSE",
    "SPECIAL_NAPALM_STRIKE",
    "SPECIAL_CASH_HACK",
    "SPECIAL_NEUTRON_MISSILE",
    "SPECIAL_SPY_SATELLITE",
    "SPECIAL_DEFECTOR",
    "SPECIAL_TERROR_CELL",
    "SPECIAL_AMBUSH",
    "SPECIAL_BLACK_MARKET_NUKE",
    "SPECIAL_ANTHRAX_BOMB",
    "SPECIAL_SCUD_STORM",
    "SPECIAL_DEMORALIZE_OBSOLETE",
    "SPECIAL_CRATE_DROP",
    "SPECIAL_A10_THUNDERBOLT_STRIKE",
    "SPECIAL_DETONATE_DIRTY_NUKE",
    "SPECIAL_ARTILLERY_BARRAGE",
    "SPECIAL_MISSILE_DEFENDER_LASER_GUIDED_MISSILES",
    "SPECIAL_REMOTE_CHARGES",
    "SPECIAL_TIMED_CHARGES",
    "SPECIAL_HELIX_NAPALM_BOMB",
    "SPECIAL_HACKER_DISABLE_BUILDING",
    "SPECIAL_TANKHUNTER_TNT_ATTACK",
    "SPECIAL_BLACKLOTUS_CAPTURE_BUILDING",
    "SPECIAL_BLACKLOTUS_DISABLE_VEHICLE_HACK",
    "SPECIAL_BLACKLOTUS_STEAL_CASH_HACK",
    "SPECIAL_INFANTRY_CAPTURE_BUILDING",
    "SPECIAL_RADAR_VAN_SCAN",
    "SPECIAL_SPY_DRONE",
    "SPECIAL_DISGUISE_AS_VEHICLE",
    "SPECIAL_BOOBY_TRAP",
    "SPECIAL_REPAIR_VEHICLES",
    "SPECIAL_PARTICLE_UPLINK_CANNON",
    "SPECIAL_CASH_BOUNTY",
    "SPECIAL_CHANGE_BATTLE_PLANS",
    "SPECIAL_CIA_INTELLIGENCE",
    "SPECIAL_CLEANUP_AREA",
    "SPECIAL_LAUNCH_BAIKONUR_ROCKET",
    "SPECIAL_SPECTRE_GUNSHIP",
    "SPECIAL_GPS_SCRAMBLER",
    "SPECIAL_FRENZY",
    "SPECIAL_SNEAK_ATTACK",
    "SPECIAL_CHINA_CARPET_BOMB",
    "EARLY_SPECIAL_CHINA_CARPET_BOMB",
    "SPECIAL_LEAFLET_DROP",
    "EARLY_SPECIAL_LEAFLET_DROP",
    "EARLY_SPECIAL_FRENZY",
    "SPECIAL_COMMUNICATIONS_DOWNLOAD",
    "EARLY_SPECIAL_REPAIR_VEHICLES",
    "SPECIAL_TANK_PARADROP",
    "SUPW_SPECIAL_PARTICLE_UPLINK_CANNON",
    "AIRF_SPECIAL_DAISY_CUTTER",
    "NUKE_SPECIAL_CLUSTER_MINES",
    "NUKE_SPECIAL_NEUTRON_MISSILE",
    "AIRF_SPECIAL_A10_THUNDERBOLT_STRIKE",
    "AIRF_SPECIAL_SPECTRE_GUNSHIP",
    "INFA_SPECIAL_PARADROP_AMERICA",
    "SLTH_SPECIAL_GPS_SCRAMBLER",
    "AIRF_SPECIAL_CARPET_BOMB",
    "SUPR_SPECIAL_CRUISE_MISSILE",
    "LAZR_SPECIAL_PARTICLE_UPLINK_CANNON",
    "SUPW_SPECIAL_NEUTRON_MISSILE",
    "SPECIAL_BATTLESHIP_BOMBARDMENT",
];

/// `TheAcademyClassificationTypeNames`.
pub const ACADEMY_CLASSIFICATION_NAMES: [&str; 3] =
    ["ACT_NONE", "ACT_UPGRADE_RADAR", "ACT_SUPERPOWER"];

/// The template `SpecialPower` blocks start from when it is defined.
pub const DEFAULT_SPECIAL_POWER: &[u8] = b"DefaultSpecialPower";

/// `SpecialPowerTemplate`. Times are in frames.
#[derive(Debug, Clone, PartialEq)]
pub struct SpecialPowerTemplate {
    pub name: Vec<u8>,
    /// 1 for the first template defined, counting up.
    pub id: u32,
    /// An index into [`SPECIAL_POWER_NAMES`].
    pub power_type: usize,
    pub reload_time: u32,
    pub required_science: ScienceType,
    /// The `AudioEventRTS` event names; `NoSound` leaves them unchanged.
    pub initiate_sound: Vec<u8>,
    pub initiate_at_location_sound: Vec<u8>,
    pub public_timer: bool,
    pub detection_time: u32,
    pub shared_synced_timer: bool,
    pub view_object_duration: u32,
    pub view_object_range: f32,
    pub radius_cursor_radius: f32,
    pub shortcut_power: bool,
    /// An index into [`ACADEMY_CLASSIFICATION_NAMES`]; the constructor
    /// leaves it as the memory pool's zero.
    pub academy_classification: usize,
}

impl Default for SpecialPowerTemplate {
    fn default() -> Self {
        Self {
            name: Vec::new(),
            id: 0,
            power_type: 0,
            reload_time: 0,
            required_science: SCIENCE_INVALID,
            initiate_sound: Vec::new(),
            initiate_at_location_sound: Vec::new(),
            public_timer: false,
            detection_time: LOGICFRAMES_PER_SECOND * 10,
            shared_synced_timer: false,
            view_object_duration: 0,
            view_object_range: 0.0,
            radius_cursor_radius: 0.0,
            shortcut_power: false,
            academy_classification: 0,
        }
    }
}

/// `SpecialPowerStore`, in definition order.
#[derive(Debug, Default, Clone)]
pub struct SpecialPowerStore {
    pub templates: Vec<SpecialPowerTemplate>,
    pub next_id: u32,
}

impl SpecialPowerStore {
    /// `SpecialPowerStore::findSpecialPowerTemplate`: the name matches
    /// exactly, case included.
    pub fn find(&self, name: &[u8]) -> Option<&SpecialPowerTemplate> {
        self.templates.iter().find(|power| power.name == name)
    }

    /// `SpecialPowerStore::findSpecialPowerTemplateByID`: the template whose
    /// `m_id` is `id`, as `GameLogicDispatch` looks a power up from a
    /// message's integer argument.
    pub fn find_by_id(&self, id: u32) -> Option<&SpecialPowerTemplate> {
        self.templates.iter().find(|power| power.id == id)
    }
}

struct Parse<'s> {
    power: &'s mut SpecialPowerTemplate,
    sciences: &'s ScienceStore,
    name_keys: &'s mut NameKeyGenerator,
}

fn required_science(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let token = ini.token(SEPS)?.to_vec();
    parse.power.required_science = scan_science(ini, &token, parse.sciences, parse.name_keys)?;
    Ok(())
}

fn initiate_sound(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse_audio_event_rts(ini, &mut parse.power.initiate_sound)
}

fn initiate_at_location_sound(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse_audio_event_rts(ini, &mut parse.power.initiate_at_location_sound)
}

type P<'s> = Parse<'s>;
field!(
    reload_time,
    P<'_>,
    power.reload_time,
    parse_duration_unsigned_int
);
field!(public_timer, P<'_>, power.public_timer, Ini::parse_bool);
field!(power_type, P<'_>, power.power_type, |ini: &mut Ini<'_>| ini
    .parse_index_list(&SPECIAL_POWER_NAMES));
field!(
    detection_time,
    P<'_>,
    power.detection_time,
    parse_duration_unsigned_int
);
field!(
    shared_synced_timer,
    P<'_>,
    power.shared_synced_timer,
    Ini::parse_bool
);
field!(
    view_object_duration,
    P<'_>,
    power.view_object_duration,
    parse_duration_unsigned_int
);
field!(
    view_object_range,
    P<'_>,
    power.view_object_range,
    Ini::parse_real
);
field!(
    radius_cursor_radius,
    P<'_>,
    power.radius_cursor_radius,
    Ini::parse_real
);
field!(shortcut_power, P<'_>, power.shortcut_power, Ini::parse_bool);
field!(
    academy_classification,
    P<'_>,
    power.academy_classification,
    |ini: &mut Ini<'_>| ini.parse_index_list(&ACADEMY_CLASSIFICATION_NAMES)
);

/// `SpecialPowerStore::parseSpecialPowerDefinition`. A new template copies
/// `DefaultSpecialPower` if that is defined, takes the next ID and is
/// stored before its block is read, so a failed block keeps the fields read
/// so far. Defining a name again is `INI_INVALID_DATA` before its block is
/// read. Names are not keyed.
///
/// A map's `INI_LOAD_CREATE_OVERRIDES` of a defined name reads into a copy
/// of its final override chained behind it, and every getter but the
/// academy's classification reads the final override (`getFO`,
/// `reference/ea-SpecialPower.cpp:144-190`, `SpecialPower.h`). The store
/// is loaded afresh for each game, where `SpecialPowerStore::reset`
/// drops the overrides, so the block is read into the stored template in
/// place, its academy classification kept. A map's new name is stored as
/// any other.
pub fn parse_definition(
    ini: &mut Ini<'_>,
    store: &mut SpecialPowerStore,
    sciences: &ScienceStore,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    if ini.load_type() == LoadType::CreateOverrides {
        if let Some(index) = store.templates.iter().position(|p| p.name == name) {
            let academy = store.templates[index].academy_classification;
            let result = parse_fields(ini, &mut store.templates[index], sciences, name_keys);
            store.templates[index].academy_classification = academy;
            return result;
        }
    }
    if store.find(&name).is_some() {
        let detail = format!(
            "special power {} defined again",
            String::from_utf8_lossy(&name)
        );
        return Err(ini.error(IniErrorKind::InvalidData, detail));
    }
    let mut power = store
        .find(DEFAULT_SPECIAL_POWER)
        .cloned()
        .unwrap_or_default();
    store.next_id += 1;
    power.name = name;
    power.id = store.next_id;
    store.templates.push(power);
    let power = store.templates.last_mut().expect("just pushed");
    parse_fields(ini, power, sciences, name_keys)
}

/// `initFromINI` with the special power's field table.
fn parse_fields(
    ini: &mut Ini<'_>,
    power: &mut SpecialPowerTemplate,
    sciences: &ScienceStore,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<()> {
    let mut parse = Parse {
        power,
        sciences,
        name_keys,
    };
    let fields: &[(&[u8], FieldParser<Parse<'_>>)] = &[
        (b"ReloadTime", reload_time),
        (b"RequiredScience", required_science),
        (b"InitiateSound", initiate_sound),
        (b"InitiateAtLocationSound", initiate_at_location_sound),
        (b"PublicTimer", public_timer),
        (b"Enum", power_type),
        (b"DetectionTime", detection_time),
        (b"SharedSyncedTimer", shared_synced_timer),
        (b"ViewObjectDuration", view_object_duration),
        (b"ViewObjectRange", view_object_range),
        (b"RadiusCursorRadius", radius_cursor_radius),
        (b"ShortcutPower", shortcut_power),
        (b"AcademyClassify", academy_classification),
    ];
    ini.init_from_ini(&mut parse, fields)
}
