// Based on EA's ParticleUplinkCannonUpdate.cpp and .h,
// SpectreGunshipUpdate.cpp and .h, MissileLauncherBuildingUpdate.cpp and
// .h, SpectreGunshipDeploymentUpdate.cpp and .h, BattlePlanUpdate.cpp and
// .h and NeutronMissileUpdate.cpp and .h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Superweapon update module data: the particle uplink cannon, the Spectre
//! gunship, its deployment, missile launcher buildings, battle plans and
//! neutron missiles.
use super::{kind_of, particle_system, ModuleRefs, MAX_HEALTH_CHANGE_TYPE_NAMES};
use crate::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use crate::fields::{
    parse_angular_velocity_real, parse_audio_event_rts, parse_duration_unsigned_int,
};
use crate::radius_decal::{self, RadiusDecalTemplate};
use crate::science::{scan_science, ScienceType, SCIENCE_INVALID};
use oxide_hour_core::name_key::NameKey;
use oxide_hour_formats::ini::{Ini, IniResult};

/// `DAMAGE_LASER`, an index into [`DAMAGE_TYPE_NAMES`].
const DAMAGE_LASER: usize = 7;
/// `DEATH_LASERED`, an index into [`DEATH_NAMES`].
const DEATH_LASERED: usize = 9;

/// `ParticleUplinkCannonUpdateModuleData`. Names of particle systems,
/// lasers, bones, sounds and objects are kept as written.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleUplinkCannonUpdateModuleData {
    /// Looked up by exact name; a name not found is nothing.
    pub special_power: Option<Vec<u8>>,
    /// Frames.
    pub begin_charge_frames: u32,
    pub raise_antenna_frames: u32,
    pub ready_delay_frames: u32,
    pub width_grow_frames: u32,
    pub beam_travel_frames: u32,
    pub total_firing_frames: u32,
    /// `DelayBetweenLaunchFX`.
    pub frames_between_launch_fx_refresh: u32,
    /// `OuterEffectBoneName`.
    pub outer_effect_base_bone_name: Vec<u8>,
    pub outer_effect_num_bones: u32,
    pub outer_nodes_light_flare_particle_system_name: Vec<u8>,
    pub outer_nodes_medium_flare_particle_system_name: Vec<u8>,
    pub outer_nodes_intense_flare_particle_system_name: Vec<u8>,
    pub connector_bone_name: Vec<u8>,
    pub connector_medium_laser_name: Vec<u8>,
    pub connector_intense_laser_name: Vec<u8>,
    /// `ConnectorMediumFlare`.
    pub connector_medium_flare_particle_system_name: Vec<u8>,
    /// `ConnectorIntenseFlare`.
    pub connector_intense_flare_particle_system_name: Vec<u8>,
    pub laser_base_light_flare_particle_system_name: Vec<u8>,
    pub laser_base_medium_flare_particle_system_name: Vec<u8>,
    pub laser_base_intense_flare_particle_system_name: Vec<u8>,
    pub fire_bone_name: Vec<u8>,
    pub particle_beam_laser_name: Vec<u8>,
    /// FX list name keys; `None` when not found.
    pub ground_hit_fx: Option<NameKey>,
    pub beam_launch_fx: Option<NameKey>,
    pub swath_of_death_distance: f32,
    pub swath_of_death_amplitude: f32,
    pub total_scorch_marks: u32,
    pub scorch_mark_scalar: f32,
    pub total_damage_pulses: u32,
    pub damage_per_second: f32,
    /// An index into [`DAMAGE_TYPE_NAMES`]; `LASER` by default.
    pub damage_type: usize,
    /// An index into [`DEATH_NAMES`]; `LASERED` by default.
    pub death_type: usize,
    pub damage_radius_scalar: f32,
    pub reveal_range: f32,
    /// `PoweringUpSoundLoop`.
    pub powerup_sound_name: Vec<u8>,
    /// `UnpackToIdleSoundLoop`.
    pub unpack_to_ready_sound_name: Vec<u8>,
    /// `FiringToPackSoundLoop`.
    pub firing_to_idle_sound_name: Vec<u8>,
    /// `GroundAnnihilationSoundLoop`.
    pub annihilation_sound_name: Vec<u8>,
    pub damage_pulse_remnant_object_name: Vec<u8>,
    pub manual_driving_speed: f32,
    pub manual_fast_driving_speed: f32,
    /// Frames.
    pub double_click_to_fast_drive_delay: u32,
}

impl Default for ParticleUplinkCannonUpdateModuleData {
    fn default() -> Self {
        Self {
            special_power: None,
            begin_charge_frames: 0,
            raise_antenna_frames: 0,
            ready_delay_frames: 0,
            width_grow_frames: 0,
            beam_travel_frames: 0,
            total_firing_frames: 0,
            frames_between_launch_fx_refresh: 30,
            outer_effect_base_bone_name: Vec::new(),
            outer_effect_num_bones: 0,
            outer_nodes_light_flare_particle_system_name: Vec::new(),
            outer_nodes_medium_flare_particle_system_name: Vec::new(),
            outer_nodes_intense_flare_particle_system_name: Vec::new(),
            connector_bone_name: Vec::new(),
            connector_medium_laser_name: Vec::new(),
            connector_intense_laser_name: Vec::new(),
            connector_medium_flare_particle_system_name: Vec::new(),
            connector_intense_flare_particle_system_name: Vec::new(),
            laser_base_light_flare_particle_system_name: Vec::new(),
            laser_base_medium_flare_particle_system_name: Vec::new(),
            laser_base_intense_flare_particle_system_name: Vec::new(),
            fire_bone_name: Vec::new(),
            particle_beam_laser_name: Vec::new(),
            ground_hit_fx: None,
            beam_launch_fx: None,
            swath_of_death_distance: 0.0,
            swath_of_death_amplitude: 0.0,
            total_scorch_marks: 0,
            scorch_mark_scalar: 1.0,
            total_damage_pulses: 0,
            damage_per_second: 0.0,
            damage_type: DAMAGE_LASER,
            death_type: DEATH_LASERED,
            damage_radius_scalar: 1.0,
            reveal_range: 0.0,
            powerup_sound_name: Vec::new(),
            unpack_to_ready_sound_name: Vec::new(),
            firing_to_idle_sound_name: Vec::new(),
            annihilation_sound_name: Vec::new(),
            damage_pulse_remnant_object_name: Vec::new(),
            manual_driving_speed: 0.0,
            manual_fast_driving_speed: 0.0,
            double_click_to_fast_drive_delay: 500,
        }
    }
}

/// `ParticleUplinkCannonUpdateModuleData`: `ModuleData`'s (empty) table,
/// then its own.
pub(crate) fn particle_uplink_cannon_field(
    ini: &mut Ini<'_>,
    data: &mut ParticleUplinkCannonUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    let d = data;
    match field {
        b"SpecialPowerTemplate" => d.special_power = refs.special_power(ini)?,
        b"BeginChargeTime" => d.begin_charge_frames = parse_duration_unsigned_int(ini)?,
        b"RaiseAntennaTime" => d.raise_antenna_frames = parse_duration_unsigned_int(ini)?,
        b"ReadyDelayTime" => d.ready_delay_frames = parse_duration_unsigned_int(ini)?,
        b"WidthGrowTime" => d.width_grow_frames = parse_duration_unsigned_int(ini)?,
        b"BeamTravelTime" => d.beam_travel_frames = parse_duration_unsigned_int(ini)?,
        b"TotalFiringTime" => d.total_firing_frames = parse_duration_unsigned_int(ini)?,
        b"RevealRange" => d.reveal_range = ini.parse_real()?,
        b"OuterEffectBoneName" => d.outer_effect_base_bone_name = ini.ascii_string(),
        b"OuterEffectNumBones" => d.outer_effect_num_bones = ini.parse_unsigned_int()?,
        b"OuterNodesLightFlareParticleSystem" => {
            d.outer_nodes_light_flare_particle_system_name = ini.ascii_string()
        }
        b"OuterNodesMediumFlareParticleSystem" => {
            d.outer_nodes_medium_flare_particle_system_name = ini.ascii_string()
        }
        b"OuterNodesIntenseFlareParticleSystem" => {
            d.outer_nodes_intense_flare_particle_system_name = ini.ascii_string()
        }
        b"ConnectorBoneName" => d.connector_bone_name = ini.ascii_string(),
        b"ConnectorMediumLaserName" => d.connector_medium_laser_name = ini.ascii_string(),
        b"ConnectorIntenseLaserName" => d.connector_intense_laser_name = ini.ascii_string(),
        b"ConnectorMediumFlare" => {
            d.connector_medium_flare_particle_system_name = ini.ascii_string()
        }
        b"ConnectorIntenseFlare" => {
            d.connector_intense_flare_particle_system_name = ini.ascii_string()
        }
        b"FireBoneName" => d.fire_bone_name = ini.ascii_string(),
        b"LaserBaseLightFlareParticleSystemName" => {
            d.laser_base_light_flare_particle_system_name = ini.ascii_string()
        }
        b"LaserBaseMediumFlareParticleSystemName" => {
            d.laser_base_medium_flare_particle_system_name = ini.ascii_string()
        }
        b"LaserBaseIntenseFlareParticleSystemName" => {
            d.laser_base_intense_flare_particle_system_name = ini.ascii_string()
        }
        b"ParticleBeamLaserName" => d.particle_beam_laser_name = ini.ascii_string(),
        b"SwathOfDeathDistance" => d.swath_of_death_distance = ini.parse_real()?,
        b"SwathOfDeathAmplitude" => d.swath_of_death_amplitude = ini.parse_real()?,
        b"TotalScorchMarks" => d.total_scorch_marks = ini.parse_unsigned_int()?,
        b"ScorchMarkScalar" => d.scorch_mark_scalar = ini.parse_real()?,
        b"BeamLaunchFX" => d.beam_launch_fx = refs.fx_list(ini)?,
        b"DelayBetweenLaunchFX" => {
            d.frames_between_launch_fx_refresh = parse_duration_unsigned_int(ini)?
        }
        b"GroundHitFX" => d.ground_hit_fx = refs.fx_list(ini)?,
        b"DamagePerSecond" => d.damage_per_second = ini.parse_real()?,
        b"TotalDamagePulses" => d.total_damage_pulses = ini.parse_unsigned_int()?,
        // `DamageTypeFlags::parseSingleBitFromINI`.
        b"DamageType" => d.damage_type = ini.parse_index_list(&DAMAGE_TYPE_NAMES)?,
        b"DeathType" => d.death_type = ini.parse_index_list(&DEATH_NAMES)?,
        b"DamageRadiusScalar" => d.damage_radius_scalar = ini.parse_real()?,
        b"PoweringUpSoundLoop" => d.powerup_sound_name = ini.ascii_string(),
        b"UnpackToIdleSoundLoop" => d.unpack_to_ready_sound_name = ini.ascii_string(),
        b"FiringToPackSoundLoop" => d.firing_to_idle_sound_name = ini.ascii_string(),
        b"GroundAnnihilationSoundLoop" => d.annihilation_sound_name = ini.ascii_string(),
        b"DamagePulseRemnantObjectName" => d.damage_pulse_remnant_object_name = ini.ascii_string(),
        b"ManualDrivingSpeed" => d.manual_driving_speed = ini.parse_real()?,
        b"ManualFastDrivingSpeed" => d.manual_fast_driving_speed = ini.parse_real()?,
        b"DoubleClickToFastDriveDelay" => {
            d.double_click_to_fast_drive_delay = parse_duration_unsigned_int(ini)?
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `SpectreGunshipUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct SpectreGunshipUpdateModuleData {
    /// Looked up by exact name; a name not found is nothing.
    pub special_power: Option<Vec<u8>>,
    /// A weapon name key; `None` when not found.
    pub howitzer_weapon: Option<NameKey>,
    /// An object name, kept as written.
    pub gattling_template_name: Vec<u8>,
    pub attack_area_decal: RadiusDecalTemplate,
    pub targeting_reticle_decal: RadiusDecalTemplate,
    /// `OrbitTime`, in frames.
    pub orbit_frames: u32,
    /// Frames.
    pub howitzer_firing_rate: u32,
    pub howitzer_follow_lag: u32,
    pub attack_area_radius: f32,
    pub targeting_reticle_radius: f32,
    pub gunship_orbit_radius: f32,
    pub strafing_increment: f32,
    pub orbit_insertion_slope: f32,
    pub random_offset_for_howitzer: f32,
    /// A particle system name, kept as written.
    pub gattling_strafe_fx_particle_system: Vec<u8>,
}

impl Default for SpectreGunshipUpdateModuleData {
    fn default() -> Self {
        Self {
            special_power: None,
            howitzer_weapon: None,
            gattling_template_name: Vec::new(),
            attack_area_decal: RadiusDecalTemplate::default(),
            targeting_reticle_decal: RadiusDecalTemplate::default(),
            orbit_frames: 0,
            howitzer_firing_rate: 10,
            howitzer_follow_lag: 0,
            attack_area_radius: 200.0,
            targeting_reticle_radius: 25.0,
            gunship_orbit_radius: 250.0,
            strafing_increment: 20.0,
            orbit_insertion_slope: 0.7,
            random_offset_for_howitzer: 20.0,
            gattling_strafe_fx_particle_system: Vec::new(),
        }
    }
}

/// `SpectreGunshipUpdateModuleData`: `ModuleData`'s (empty) table, then its
/// own.
pub(crate) fn spectre_gunship_field(
    ini: &mut Ini<'_>,
    data: &mut SpectreGunshipUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"SpecialPowerTemplate" => data.special_power = refs.special_power(ini)?,
        b"GattlingTemplateName" => data.gattling_template_name = ini.ascii_string(),
        b"HowitzerFiringRate" => data.howitzer_firing_rate = parse_duration_unsigned_int(ini)?,
        b"OrbitTime" => data.orbit_frames = parse_duration_unsigned_int(ini)?,
        b"HowitzerFollowLag" => data.howitzer_follow_lag = parse_duration_unsigned_int(ini)?,
        b"AttackAreaRadius" => data.attack_area_radius = ini.parse_real()?,
        b"StrafingIncrement" => data.strafing_increment = ini.parse_real()?,
        b"OrbitInsertionSlope" => data.orbit_insertion_slope = ini.parse_real()?,
        b"RandomOffsetForHowitzer" => data.random_offset_for_howitzer = ini.parse_real()?,
        b"TargetingReticleRadius" => data.targeting_reticle_radius = ini.parse_real()?,
        b"GunshipOrbitRadius" => data.gunship_orbit_radius = ini.parse_real()?,
        b"HowitzerWeaponTemplate" => data.howitzer_weapon = refs.weapon(ini)?,
        b"GattlingStrafeFXParticleSystem" => {
            data.gattling_strafe_fx_particle_system = particle_system(ini)?
        }
        b"AttackAreaDecal" => radius_decal::parse(ini, &mut data.attack_area_decal)?,
        b"TargetingReticleDecal" => radius_decal::parse(ini, &mut data.targeting_reticle_decal)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `MissileLauncherBuildingUpdateModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MissileLauncherBuildingUpdateModuleData {
    /// Looked up by exact name; a name not found is nothing.
    pub special_power: Option<Vec<u8>>,
    /// Frames.
    pub door_open_time: u32,
    pub door_wait_open_time: u32,
    /// `DoorCloseTime`.
    pub door_closing_time: u32,
    /// FX list name keys; `None` when not found.
    pub opening_fx: Option<NameKey>,
    pub open_fx: Option<NameKey>,
    pub waiting_to_close_fx: Option<NameKey>,
    pub closing_fx: Option<NameKey>,
    pub closed_fx: Option<NameKey>,
    /// An audio event name, kept as written.
    pub open_idle_audio: Vec<u8>,
}

/// `MissileLauncherBuildingUpdateModuleData`: `UpdateModuleData`'s (empty)
/// table, then its own.
pub(crate) fn missile_launcher_building_field(
    ini: &mut Ini<'_>,
    data: &mut MissileLauncherBuildingUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"SpecialPowerTemplate" => data.special_power = refs.special_power(ini)?,
        b"DoorOpenTime" => data.door_open_time = parse_duration_unsigned_int(ini)?,
        b"DoorWaitOpenTime" => data.door_wait_open_time = parse_duration_unsigned_int(ini)?,
        b"DoorCloseTime" => data.door_closing_time = parse_duration_unsigned_int(ini)?,
        b"DoorOpeningFX" => data.opening_fx = refs.fx_list(ini)?,
        b"DoorOpenFX" => data.open_fx = refs.fx_list(ini)?,
        b"DoorWaitingToCloseFX" => data.waiting_to_close_fx = refs.fx_list(ini)?,
        b"DoorClosingFX" => data.closing_fx = refs.fx_list(ini)?,
        b"DoorClosedFX" => data.closed_fx = refs.fx_list(ini)?,
        b"DoorOpenIdleAudio" => parse_audio_event_rts(ini, &mut data.open_idle_audio)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `TheGunshipCreateLocTypeNames`, in `GunshipCreateLocType` order.
pub const GUNSHIP_CREATE_LOC_NAMES: [&str; 4] = [
    "CREATE_AT_EDGE_NEAR_SOURCE",
    "CREATE_AT_EDGE_FARTHEST_FROM_SOURCE",
    "CREATE_AT_EDGE_NEAR_TARGET",
    "CREATE_AT_EDGE_FARTHEST_FROM_TARGET",
];

/// `SpectreGunshipDeploymentUpdateModuleData`. Fields its table and
/// constructor leave alone start at zero or empty.
#[derive(Debug, Clone, PartialEq)]
pub struct SpectreGunshipDeploymentUpdateModuleData {
    /// Looked up by exact name; a name not found is nothing.
    pub special_power: Option<Vec<u8>>,
    /// `RequiredScience`.
    pub extra_required_science: ScienceType,
    /// Never read.
    pub howitzer_weapon: Option<NameKey>,
    /// An object name, kept as written.
    pub gunship_template_name: Vec<u8>,
    /// Never read.
    pub gattling_template_name: Vec<u8>,
    pub attack_area_decal: RadiusDecalTemplate,
    pub targeting_reticle_decal: RadiusDecalTemplate,
    pub orbit_frames: u32,
    pub attack_area_radius: f32,
    pub targeting_reticle_radius: f32,
    pub gunship_orbit_radius: f32,
    /// `CreateLocation`: an index into [`GUNSHIP_CREATE_LOC_NAMES`].
    pub create_loc: usize,
    pub gattling_strafe_fx_particle_system: Vec<u8>,
}

impl Default for SpectreGunshipDeploymentUpdateModuleData {
    fn default() -> Self {
        Self {
            special_power: None,
            extra_required_science: SCIENCE_INVALID,
            howitzer_weapon: None,
            gunship_template_name: Vec::new(),
            gattling_template_name: Vec::new(),
            attack_area_decal: RadiusDecalTemplate::default(),
            targeting_reticle_decal: RadiusDecalTemplate::default(),
            orbit_frames: 0,
            attack_area_radius: 200.0,
            targeting_reticle_radius: 0.0,
            gunship_orbit_radius: 0.0,
            create_loc: 3,
            gattling_strafe_fx_particle_system: Vec::new(),
        }
    }
}

/// `SpectreGunshipDeploymentUpdateModuleData`: `ModuleData`'s (empty)
/// table, then its own.
pub(crate) fn spectre_gunship_deployment_field(
    ini: &mut Ini<'_>,
    data: &mut SpectreGunshipDeploymentUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"GunshipTemplateName" => data.gunship_template_name = ini.ascii_string(),
        b"RequiredScience" => {
            // `INI::parseScience`.
            let token = ini.owned_token()?;
            data.extra_required_science = scan_science(ini, &token, refs.sciences, refs.name_keys)?
        }
        b"SpecialPowerTemplate" => data.special_power = refs.special_power(ini)?,
        b"AttackAreaRadius" => data.attack_area_radius = ini.parse_real()?,
        b"CreateLocation" => data.create_loc = ini.parse_index_list(&GUNSHIP_CREATE_LOC_NAMES)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `BattlePlanUpdateModuleData`. Sound, label, announcement and object
/// names are kept as written.
#[derive(Debug, Clone, PartialEq)]
pub struct BattlePlanUpdateModuleData {
    /// Looked up by exact name; a name not found is nothing.
    pub special_power: Option<Vec<u8>>,
    /// Frames.
    pub bombardment_plan_animation_frames: u32,
    pub hold_the_line_plan_animation_frames: u32,
    pub search_and_destroy_plan_animation_frames: u32,
    pub transition_idle_frames: u32,
    pub bombardment_unpack_name: Vec<u8>,
    pub bombardment_pack_name: Vec<u8>,
    pub bombardment_message_label: Vec<u8>,
    pub bombardment_announcement_name: Vec<u8>,
    pub search_and_destroy_unpack_name: Vec<u8>,
    pub search_and_destroy_idle_name: Vec<u8>,
    pub search_and_destroy_pack_name: Vec<u8>,
    pub search_and_destroy_message_label: Vec<u8>,
    pub search_and_destroy_announcement_name: Vec<u8>,
    pub hold_the_line_unpack_name: Vec<u8>,
    pub hold_the_line_pack_name: Vec<u8>,
    pub hold_the_line_message_label: Vec<u8>,
    pub hold_the_line_announcement_name: Vec<u8>,
    /// `BattlePlanChangeParalyzeTime`, in frames.
    pub battle_plan_paralyze_frames: u32,
    /// Bits indexed by [`crate::thing::KIND_OF_NAMES`].
    pub valid_member_kind_of: u128,
    pub invalid_member_kind_of: u128,
    /// `HoldTheLinePlanArmorDamageScalar`.
    pub hold_the_line_armor_damage_scalar: f32,
    /// `SearchAndDestroyPlanSightRangeScalar`.
    pub search_and_destroy_sight_range_scalar: f32,
    pub strategy_center_search_and_destroy_sight_range_scalar: f32,
    pub strategy_center_search_and_destroy_detects_stealth: bool,
    pub strategy_center_hold_the_line_max_health_scalar: f32,
    /// An index into [`MAX_HEALTH_CHANGE_TYPE_NAMES`]; `PRESERVE_RATIO`
    /// by default.
    pub strategy_center_hold_the_line_max_health_change_type: usize,
    pub vision_object_name: Vec<u8>,
}

impl Default for BattlePlanUpdateModuleData {
    fn default() -> Self {
        Self {
            special_power: None,
            bombardment_plan_animation_frames: 0,
            hold_the_line_plan_animation_frames: 0,
            search_and_destroy_plan_animation_frames: 0,
            transition_idle_frames: 0,
            bombardment_unpack_name: Vec::new(),
            bombardment_pack_name: Vec::new(),
            bombardment_message_label: Vec::new(),
            bombardment_announcement_name: Vec::new(),
            search_and_destroy_unpack_name: Vec::new(),
            search_and_destroy_idle_name: Vec::new(),
            search_and_destroy_pack_name: Vec::new(),
            search_and_destroy_message_label: Vec::new(),
            search_and_destroy_announcement_name: Vec::new(),
            hold_the_line_unpack_name: Vec::new(),
            hold_the_line_pack_name: Vec::new(),
            hold_the_line_message_label: Vec::new(),
            hold_the_line_announcement_name: Vec::new(),
            battle_plan_paralyze_frames: 0,
            valid_member_kind_of: 0,
            invalid_member_kind_of: 0,
            hold_the_line_armor_damage_scalar: 1.0,
            search_and_destroy_sight_range_scalar: 1.0,
            strategy_center_search_and_destroy_sight_range_scalar: 1.0,
            strategy_center_search_and_destroy_detects_stealth: true,
            strategy_center_hold_the_line_max_health_scalar: 1.0,
            strategy_center_hold_the_line_max_health_change_type: 1,
            vision_object_name: Vec::new(),
        }
    }
}

/// `BattlePlanUpdateModuleData`: `ModuleData`'s (empty) table, then its
/// own.
pub(crate) fn battle_plan_field(
    ini: &mut Ini<'_>,
    data: &mut BattlePlanUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    let d = data;
    match field {
        b"SpecialPowerTemplate" => d.special_power = refs.special_power(ini)?,
        b"BombardmentPlanAnimationTime" => {
            d.bombardment_plan_animation_frames = parse_duration_unsigned_int(ini)?
        }
        b"HoldTheLinePlanAnimationTime" => {
            d.hold_the_line_plan_animation_frames = parse_duration_unsigned_int(ini)?
        }
        b"SearchAndDestroyPlanAnimationTime" => {
            d.search_and_destroy_plan_animation_frames = parse_duration_unsigned_int(ini)?
        }
        b"TransitionIdleTime" => d.transition_idle_frames = parse_duration_unsigned_int(ini)?,
        b"BombardmentPlanUnpackSoundName" => d.bombardment_unpack_name = ini.ascii_string(),
        b"BombardmentPlanPackSoundName" => d.bombardment_pack_name = ini.ascii_string(),
        b"BombardmentMessageLabel" => d.bombardment_message_label = ini.ascii_string(),
        b"BombardmentAnnouncementName" => d.bombardment_announcement_name = ini.ascii_string(),
        b"SearchAndDestroyPlanUnpackSoundName" => {
            d.search_and_destroy_unpack_name = ini.ascii_string()
        }
        b"SearchAndDestroyPlanIdleLoopSoundName" => {
            d.search_and_destroy_idle_name = ini.ascii_string()
        }
        b"SearchAndDestroyPlanPackSoundName" => d.search_and_destroy_pack_name = ini.ascii_string(),
        b"SearchAndDestroyMessageLabel" => d.search_and_destroy_message_label = ini.ascii_string(),
        b"SearchAndDestroyAnnouncementName" => {
            d.search_and_destroy_announcement_name = ini.ascii_string()
        }
        b"HoldTheLinePlanUnpackSoundName" => d.hold_the_line_unpack_name = ini.ascii_string(),
        b"HoldTheLinePlanPackSoundName" => d.hold_the_line_pack_name = ini.ascii_string(),
        b"HoldTheLineMessageLabel" => d.hold_the_line_message_label = ini.ascii_string(),
        b"HoldTheLineAnnouncementName" => d.hold_the_line_announcement_name = ini.ascii_string(),
        b"ValidMemberKindOf" => kind_of(ini, &mut d.valid_member_kind_of)?,
        b"InvalidMemberKindOf" => kind_of(ini, &mut d.invalid_member_kind_of)?,
        b"BattlePlanChangeParalyzeTime" => {
            d.battle_plan_paralyze_frames = parse_duration_unsigned_int(ini)?
        }
        b"HoldTheLinePlanArmorDamageScalar" => {
            d.hold_the_line_armor_damage_scalar = ini.parse_real()?
        }
        b"SearchAndDestroyPlanSightRangeScalar" => {
            d.search_and_destroy_sight_range_scalar = ini.parse_real()?
        }
        b"StrategyCenterSearchAndDestroySightRangeScalar" => {
            d.strategy_center_search_and_destroy_sight_range_scalar = ini.parse_real()?
        }
        b"StrategyCenterSearchAndDestroyDetectsStealth" => {
            d.strategy_center_search_and_destroy_detects_stealth = ini.parse_bool()?
        }
        b"StrategyCenterHoldTheLineMaxHealthScalar" => {
            d.strategy_center_hold_the_line_max_health_scalar = ini.parse_real()?
        }
        b"StrategyCenterHoldTheLineMaxHealthChangeType" => {
            d.strategy_center_hold_the_line_max_health_change_type =
                ini.parse_index_list(&MAX_HEALTH_CHANGE_TYPE_NAMES)?
        }
        b"VisionObjectName" => d.vision_object_name = ini.ascii_string(),
        _ => return Ok(false),
    }
    Ok(true)
}

/// `NeutronMissileUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct NeutronMissileUpdateModuleData {
    /// `DistanceToTravelBeforeTurning`.
    pub initial_dist: f32,
    /// Radians per frame.
    pub max_turn_rate: f32,
    pub forward_damping: f32,
    pub relative_speed: f32,
    pub target_from_directly_above: f32,
    pub special_accel_factor: f32,
    /// Frames.
    pub special_speed_time: u32,
    pub special_speed_height: f32,
    pub special_jitter_distance: f32,
    /// FX list name keys; `None` when not found.
    pub launch_fx: Option<NameKey>,
    pub ignition_fx: Option<NameKey>,
    pub delivery_decal: RadiusDecalTemplate,
    pub delivery_decal_radius: f32,
}

impl Default for NeutronMissileUpdateModuleData {
    fn default() -> Self {
        Self {
            initial_dist: 0.0,
            max_turn_rate: 999.0,
            forward_damping: 0.0,
            relative_speed: 1.0,
            target_from_directly_above: 0.0,
            special_accel_factor: 1.0,
            special_speed_time: 0,
            special_speed_height: 0.0,
            special_jitter_distance: 0.0,
            launch_fx: None,
            ignition_fx: None,
            delivery_decal: RadiusDecalTemplate::default(),
            delivery_decal_radius: 0.0,
        }
    }
}

/// `NeutronMissileUpdateModuleData`: `UpdateModuleData`'s (empty) table,
/// then its own.
pub(crate) fn neutron_missile_field(
    ini: &mut Ini<'_>,
    data: &mut NeutronMissileUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"DistanceToTravelBeforeTurning" => data.initial_dist = ini.parse_real()?,
        b"MaxTurnRate" => data.max_turn_rate = parse_angular_velocity_real(ini)?,
        b"ForwardDamping" => data.forward_damping = ini.parse_real()?,
        b"RelativeSpeed" => data.relative_speed = ini.parse_real()?,
        b"TargetFromDirectlyAbove" => data.target_from_directly_above = ini.parse_real()?,
        b"LaunchFX" => data.launch_fx = refs.fx_list(ini)?,
        b"SpecialSpeedTime" => data.special_speed_time = parse_duration_unsigned_int(ini)?,
        b"SpecialSpeedHeight" => data.special_speed_height = ini.parse_real()?,
        b"SpecialAccelFactor" => data.special_accel_factor = ini.parse_real()?,
        b"SpecialJitterDistance" => data.special_jitter_distance = ini.parse_real()?,
        b"IgnitionFX" => data.ignition_fx = refs.fx_list(ini)?,
        b"DeliveryDecal" => radius_decal::parse(ini, &mut data.delivery_decal)?,
        b"DeliveryDecalRadius" => data.delivery_decal_radius = ini.parse_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}
