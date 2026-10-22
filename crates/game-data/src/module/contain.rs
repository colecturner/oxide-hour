// Based on EA's OpenContain.cpp and .h, GarrisonContain.cpp and .h,
// TransportContain.cpp and .h, HealContain.cpp, HelixContain.cpp,
// InternetHackContain.cpp, RiderChangeContain.cpp and .h,
// MobNexusContain.cpp, TunnelContain.h, OverlordContain.cpp,
// ParachuteContain.cpp and CaveContain.h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Contain module data: what an object can hold, and how.
use super::{
    death::audio_event, die_mux_field, kind_of, DieMuxData, ModuleRefs, ALL_KIND_OF,
    LOCOMOTOR_SET_NAMES, MODEL_CONDITION_NAMES,
};
use crate::fields::{
    parse_angular_velocity_real, parse_duration_real, parse_duration_unsigned_int, scan_or_invalid,
};
use crate::thing::{KIND_OF_NAMES, WEAPON_SET_NAMES};
use crate::weapon::OBJECT_STATUS_NAMES;
use iron_dunes_formats::ini::{scan_index_list, scan_int, Ini, IniErrorKind, IniResult, SEPS};

/// `CONTAIN_MAX_UNKNOWN`: no limit.
pub const CONTAIN_MAX_UNKNOWN: i32 = -1;

/// `MAKE_KINDOF_MASK(KINDOF_INFANTRY)`, what most containers start
/// allowing.
fn infantry() -> u128 {
    let index = KIND_OF_NAMES.iter().position(|name| *name == "INFANTRY");
    1 << index.expect("INFANTRY")
}

/// `OpenContainModuleData`, which `OpenContain` reads and every container
/// starts from.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenContainModuleData {
    pub contain_max: i32,
    pub enter_sound: Vec<u8>,
    pub exit_sound: Vec<u8>,
    pub damage_percentage_to_units: f32,
    pub is_burned_death_to_units: bool,
    /// Bits indexed by [`KIND_OF_NAMES`]; everything by default.
    pub allow_inside_kind_of: u128,
    pub forbid_inside_kind_of: u128,
    pub passengers_allowed_to_fire: bool,
    pub passengers_in_turret: bool,
    pub number_of_exit_paths: i32,
    /// Frames.
    pub door_open_time: u32,
    pub weapon_bonus_passed_to_passengers: bool,
    pub allow_allies_inside: bool,
    pub allow_enemies_inside: bool,
    pub allow_neutral_inside: bool,
    pub die_mux: DieMuxData,
}

impl Default for OpenContainModuleData {
    fn default() -> Self {
        Self {
            contain_max: CONTAIN_MAX_UNKNOWN,
            enter_sound: Vec::new(),
            exit_sound: Vec::new(),
            damage_percentage_to_units: 0.0,
            is_burned_death_to_units: true,
            allow_inside_kind_of: ALL_KIND_OF,
            forbid_inside_kind_of: 0,
            passengers_allowed_to_fire: false,
            passengers_in_turret: false,
            number_of_exit_paths: 1,
            door_open_time: 1,
            weapon_bonus_passed_to_passengers: false,
            allow_allies_inside: true,
            allow_enemies_inside: true,
            allow_neutral_inside: true,
            die_mux: DieMuxData::default(),
        }
    }
}

impl OpenContainModuleData {
    /// The defaults of a container that starts allowing only infantry.
    fn infantry_only() -> Self {
        Self {
            allow_inside_kind_of: infantry(),
            ..Self::default()
        }
    }
}

/// `OpenContainModuleData`: `UpdateModuleData`'s (empty) tables, its own,
/// then `DieMuxData`'s.
pub(crate) fn open_contain_field(
    ini: &mut Ini<'_>,
    data: &mut OpenContainModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"ContainMax" => data.contain_max = ini.parse_int()?,
        b"EnterSound" => audio_event(ini, &mut data.enter_sound)?,
        b"ExitSound" => audio_event(ini, &mut data.exit_sound)?,
        b"DamagePercentToUnits" => data.damage_percentage_to_units = ini.parse_percent_to_real()?,
        b"BurnedDeathToUnits" => data.is_burned_death_to_units = ini.parse_bool()?,
        b"AllowInsideKindOf" => kind_of(ini, &mut data.allow_inside_kind_of)?,
        b"ForbidInsideKindOf" => kind_of(ini, &mut data.forbid_inside_kind_of)?,
        b"PassengersAllowedToFire" => data.passengers_allowed_to_fire = ini.parse_bool()?,
        b"PassengersInTurret" => data.passengers_in_turret = ini.parse_bool()?,
        b"NumberOfExitPaths" => data.number_of_exit_paths = ini.parse_int()?,
        b"DoorOpenTime" => data.door_open_time = parse_duration_unsigned_int(ini)?,
        b"WeaponBonusPassedToPassengers" => {
            data.weapon_bonus_passed_to_passengers = ini.parse_bool()?
        }
        b"AllowAlliesInside" => data.allow_allies_inside = ini.parse_bool()?,
        b"AllowEnemiesInside" => data.allow_enemies_inside = ini.parse_bool()?,
        b"AllowNeutralInside" => data.allow_neutral_inside = ini.parse_bool()?,
        _ => return die_mux_field(ini, &mut data.die_mux, field),
    }
    Ok(true)
}

/// An object to start inside the container: `InitialRoster` and
/// `InitialPayload`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InitialContents {
    pub template_name: Vec<u8>,
    pub count: i32,
}

/// `parseInitialRoster` and `parseInitialPayload`: a template name, then
/// an optional count (1 when absent).
fn initial_contents(ini: &mut Ini<'_>) -> IniResult<InitialContents> {
    let template_name = ini.token(SEPS)?.to_vec();
    let count = match ini.token_or_none(SEPS).map(<[u8]>::to_vec) {
        Some(token) => scan_or_invalid(ini, &token, scan_int)?,
        None => 1,
    };
    Ok(InitialContents {
        template_name,
        count,
    })
}

data_class! {
    /// `GarrisonContainModuleData`.
    GarrisonContainModuleData, garrison_field:
        open: OpenContainModuleData [OpenContainModuleData::infantry_only()] = open_contain_field {
        mobile_garrison: bool = false,
        heal_objects: bool = false,
        /// Frames.
        frames_for_full_heal: f32 = 1.0,
        initial_roster: InitialContents = InitialContents::default(),
        immune_to_clear_building_attacks: bool = false,
        is_enclosing_container: bool = true,
    }
    |ini, data, _refs| {
        b"MobileGarrison" => data.mobile_garrison = ini.parse_bool()?,
        b"HealObjects" => data.heal_objects = ini.parse_bool()?,
        b"TimeForFullHeal" => data.frames_for_full_heal = parse_duration_real(ini)?,
        b"InitialRoster" => data.initial_roster = initial_contents(ini)?,
        b"ImmuneToClearBuildingAttacks" => {
            data.immune_to_clear_building_attacks = ini.parse_bool()?
        },
        b"IsEnclosingContainer" => data.is_enclosing_container = ini.parse_bool()?,
    }
}

data_class! {
    /// `TransportContainModuleData`, which `TransportContain` and
    /// `RailedTransportContain` read.
    TransportContainModuleData, transport_field:
        open: OpenContainModuleData [OpenContainModuleData::infantry_only()] = open_contain_field {
        slot_capacity: i32 = 0,
        scatter_nearby_on_exit: bool = true,
        orient_like_container_on_exit: bool = false,
        keep_container_velocity_on_exit: bool = false,
        go_aggressive_on_exit: bool = false,
        reset_mood_check_time_on_exit: bool = true,
        destroy_riders_who_are_not_free_to_exit: bool = false,
        exit_bone: Vec<u8> = Vec::new(),
        exit_pitch_rate: f32 = 0.0,
        initial_payload: InitialContents = InitialContents::default(),
        health_regen: f32 = 0.0,
        /// Frames.
        exit_delay: u32 = 0,
        armed_riders_upgrade_weapon_set: bool = false,
        is_delay_exit_in_air: bool = false,
    }
    |ini, data, _refs| {
        b"Slots" => data.slot_capacity = ini.parse_int()?,
        b"ScatterNearbyOnExit" => data.scatter_nearby_on_exit = ini.parse_bool()?,
        b"OrientLikeContainerOnExit" => data.orient_like_container_on_exit = ini.parse_bool()?,
        b"KeepContainerVelocityOnExit" => {
            data.keep_container_velocity_on_exit = ini.parse_bool()?
        },
        b"GoAggressiveOnExit" => data.go_aggressive_on_exit = ini.parse_bool()?,
        b"ResetMoodCheckTimeOnExit" => data.reset_mood_check_time_on_exit = ini.parse_bool()?,
        b"DestroyRidersWhoAreNotFreeToExit" => {
            data.destroy_riders_who_are_not_free_to_exit = ini.parse_bool()?
        },
        b"ExitBone" => data.exit_bone = ini.ascii_string(),
        b"ExitPitchRate" => data.exit_pitch_rate = parse_angular_velocity_real(ini)?,
        b"InitialPayload" => data.initial_payload = initial_contents(ini)?,
        b"HealthRegen%PerSec" => data.health_regen = ini.parse_real()?,
        b"ExitDelay" => data.exit_delay = parse_duration_unsigned_int(ini)?,
        b"ArmedRidersUpgradeMyWeaponSet" => {
            data.armed_riders_upgrade_weapon_set = ini.parse_bool()?
        },
        b"DelayExitInAir" => data.is_delay_exit_in_air = ini.parse_bool()?,
    }
}

data_class! {
    /// `HealContainModuleData`. It keeps `OpenContainModuleData`'s
    /// defaults, so anything may enter.
    HealContainModuleData, heal_field: open: OpenContainModuleData = open_contain_field {
        /// Frames.
        frames_for_full_heal: u32 = 0,
    }
    |ini, data, _refs| {
        b"TimeForFullHeal" => data.frames_for_full_heal = parse_duration_unsigned_int(ini)?,
    }
}

/// `INI::parseAsciiStringVectorAppend`: the rest of the line's tokens,
/// added to the list.
fn append_names(ini: &mut Ini<'_>, list: &mut Vec<Vec<u8>>) {
    while let Some(token) = ini.token_or_none(SEPS) {
        list.push(token.to_vec());
    }
}

data_class! {
    /// `HelixContainModuleData`.
    HelixContainModuleData, helix_field: transport: TransportContainModuleData = transport_field {
        payload_template_names: Vec<Vec<u8>> = Vec::new(),
        draw_pips: bool = true,
    }
    |ini, data, _refs| {
        b"PayloadTemplateName" => append_names(ini, &mut data.payload_template_names),
        b"ShouldDrawPips" => data.draw_pips = ini.parse_bool()?,
    }
}

data_class! {
    /// `InternetHackContainModuleData`, which adds nothing.
    InternetHackContainModuleData, internet_hack_field:
        transport: TransportContainModuleData = transport_field {}
    |_ini, _data, _refs| {}
}

/// `RiderInfo`, one of a `RiderChangeContain`'s riders.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RiderInfo {
    pub template_name: Vec<u8>,
    /// An index into [`MODEL_CONDITION_NAMES`].
    pub model_condition: usize,
    /// An index into [`WEAPON_SET_NAMES`].
    pub weapon_set_flag: usize,
    /// An index into [`OBJECT_STATUS_NAMES`].
    pub object_status: usize,
    pub command_set: Vec<u8>,
    /// An index into [`LOCOMOTOR_SET_NAMES`].
    pub locomotor_set: usize,
}

/// `RiderChangeContainModuleData::parseRiderInfo`: a template, a model
/// condition, a weapon set flag, an object status, a command set and a
/// locomotor set.
fn rider_info(ini: &mut Ini<'_>) -> IniResult<RiderInfo> {
    let template_name = ini.token(SEPS)?.to_vec();
    let model_condition = ini.parse_index_list(&MODEL_CONDITION_NAMES)?;
    let weapon_set_flag = ini.parse_index_list(&WEAPON_SET_NAMES)?;
    let object_status = ini.parse_index_list(&OBJECT_STATUS_NAMES)?;
    let command_set = ini.token(SEPS)?.to_vec();
    let token = ini.token(SEPS)?.to_vec();
    let Some(locomotor_set) = scan_index_list(&token, &LOCOMOTOR_SET_NAMES) else {
        return Err(ini.error(IniErrorKind::InvalidData, "unknown locomotor set"));
    };
    Ok(RiderInfo {
        template_name,
        model_condition,
        weapon_set_flag,
        object_status,
        command_set,
        locomotor_set,
    })
}

data_class! {
    /// `RiderChangeContainModuleData`.
    RiderChangeContainModuleData, rider_change_field:
        transport: TransportContainModuleData = transport_field {
        riders: [RiderInfo; 8] = Default::default(),
        /// Frames.
        scuttle_frames: u32 = 0,
        /// An index into [`MODEL_CONDITION_NAMES`]; `TOPPLED` by default.
        scuttle_state: usize = 0,
    }
    |ini, data, _refs| {
        b"Rider1" => data.riders[0] = rider_info(ini)?,
        b"Rider2" => data.riders[1] = rider_info(ini)?,
        b"Rider3" => data.riders[2] = rider_info(ini)?,
        b"Rider4" => data.riders[3] = rider_info(ini)?,
        b"Rider5" => data.riders[4] = rider_info(ini)?,
        b"Rider6" => data.riders[5] = rider_info(ini)?,
        b"Rider7" => data.riders[6] = rider_info(ini)?,
        b"Rider8" => data.riders[7] = rider_info(ini)?,
        b"ScuttleDelay" => data.scuttle_frames = parse_duration_unsigned_int(ini)?,
        b"ScuttleStatus" => data.scuttle_state = ini.parse_index_list(&MODEL_CONDITION_NAMES)?,
    }
}

data_class! {
    /// `MobNexusContainModuleData`.
    MobNexusContainModuleData, mob_nexus_field:
        open: OpenContainModuleData [OpenContainModuleData::infantry_only()] = open_contain_field {
        slot_capacity: i32 = 0,
        scatter_nearby_on_exit: bool = true,
        orient_like_container_on_exit: bool = false,
        keep_container_velocity_on_exit: bool = false,
        exit_bone: Vec<u8> = Vec::new(),
        exit_pitch_rate: f32 = 0.0,
        initial_payload: InitialContents = InitialContents::default(),
        health_regen: f32 = 0.0,
    }
    |ini, data, _refs| {
        b"Slots" => data.slot_capacity = ini.parse_int()?,
        b"ScatterNearbyOnExit" => data.scatter_nearby_on_exit = ini.parse_bool()?,
        b"OrientLikeContainerOnExit" => data.orient_like_container_on_exit = ini.parse_bool()?,
        b"KeepContainerVelocityOnExit" => {
            data.keep_container_velocity_on_exit = ini.parse_bool()?
        },
        b"ExitBone" => data.exit_bone = ini.ascii_string(),
        b"ExitPitchRate" => data.exit_pitch_rate = parse_angular_velocity_real(ini)?,
        b"InitialPayload" => data.initial_payload = initial_contents(ini)?,
        b"HealthRegen%PerSec" => data.health_regen = ini.parse_real()?,
    }
}

data_class! {
    /// `TunnelContainModuleData`.
    TunnelContainModuleData, tunnel_field:
        open: OpenContainModuleData [OpenContainModuleData::infantry_only()] = open_contain_field {
        /// Frames.
        frames_for_full_heal: f32 = 1.0,
    }
    |ini, data, _refs| {
        b"TimeForFullHeal" => data.frames_for_full_heal = parse_duration_real(ini)?,
    }
}

data_class! {
    /// `OverlordContainModuleData`.
    OverlordContainModuleData, overlord_field: transport: TransportContainModuleData = transport_field {
        payload_template_names: Vec<Vec<u8>> = Vec::new(),
        experience_sink_for_rider: bool = true,
    }
    |ini, data, _refs| {
        b"PayloadTemplateName" => append_names(ini, &mut data.payload_template_names),
        b"ExperienceSinkForRider" => data.experience_sink_for_rider = ini.parse_bool()?,
    }
}

data_class! {
    /// `ParachuteContainModuleData`. It keeps `OpenContainModuleData`'s
    /// defaults, so anything may enter.
    ParachuteContainModuleData, parachute_field: open: OpenContainModuleData = open_contain_field {
        pitch_rate_max: f32 = 0.0,
        roll_rate_max: f32 = 0.0,
        low_altitude_damping: f32 = 0.2,
        para_open_dist: f32 = 0.0,
        kill_when_landing_in_water_slop: f32 = 10.0,
        free_fall_damage_percent: f32 = 0.5,
        parachute_open_sound: Vec<u8> = Vec::new(),
    }
    |ini, data, _refs| {
        b"PitchRateMax" => data.pitch_rate_max = parse_angular_velocity_real(ini)?,
        b"RollRateMax" => data.roll_rate_max = parse_angular_velocity_real(ini)?,
        b"LowAltitudeDamping" => data.low_altitude_damping = ini.parse_real()?,
        b"ParachuteOpenDist" => data.para_open_dist = ini.parse_real()?,
        b"KillWhenLandingInWaterSlop" => data.kill_when_landing_in_water_slop = ini.parse_real()?,
        b"FreeFallDamagePercent" => data.free_fall_damage_percent = ini.parse_percent_to_real()?,
        b"ParachuteOpenSound" => audio_event(ini, &mut data.parachute_open_sound)?,
    }
}

data_class! {
    /// `CaveContainModuleData`.
    CaveContainModuleData, cave_field: open: OpenContainModuleData = open_contain_field {
        cave_index: i32 = 0,
    }
    |ini, data, _refs| {
        b"CaveIndex" => data.cave_index = ini.parse_int()?,
    }
}
