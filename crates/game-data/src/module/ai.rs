// Based on EA's AIUpdate.cpp and .h, TurretAI.cpp and .h,
// DeployStyleAIUpdate.h, AssaultTransportAIUpdate.h, MissileAIUpdate.cpp
// and .h, ChinookAIUpdate.cpp and .h, JetAIUpdate.cpp and .h,
// SupplyTruckAIUpdate.h, DeliverPayloadAIUpdate.h, HackInternetAIUpdate.h,
// DozerAIUpdate.cpp and .h, RailedTransportAIUpdate.cpp and .h,
// WorkerAIUpdate.h and FlightDeckBehavior.cpp and .h; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! AI update module data: how an object moves, aims and works.
use super::{kind_of, particle_system, ModuleRefs};
use crate::color::{parse_rgb_color, RgbColor};
use crate::fields::{
    invalid, parse_angle_real, parse_angular_velocity_real, parse_audio_event_rts,
    parse_bit_string32, parse_coord3d, parse_duration_real, parse_duration_unsigned_int,
    parse_velocity_real, Coord3D,
};
use crate::ocl::WEAPON_SLOT_NAMES;
use crate::radius_decal::{self, RadiusDecalTemplate};
use oxide_hour_core::name_key::NameKey;
use oxide_hour_formats::ini::{scan_index_list, Ini, IniResult, LoadType, SEPS};

/// `TheLocomotorSetNames`.
pub const LOCOMOTOR_SET_NAMES: [&str; 8] = [
    "SET_NORMAL",
    "SET_NORMAL_UPGRADED",
    "SET_FREEFALL",
    "SET_WANDER",
    "SET_PANIC",
    "SET_TAXIING",
    "SET_SUPERSONIC",
    "SET_SLUGGISH",
];

/// `TheAutoAcquireEnemiesNames`.
pub const AUTO_ACQUIRE_ENEMIES_NAMES: [&str; 5] = [
    "YES",
    "STEALTHED",
    "NO",
    "NOTWHILEATTACKING",
    "ATTACK_BUILDINGS",
];

/// `TurretAIData`, a `Turret` or `AltTurret` sub-block.
#[derive(Debug, Clone, PartialEq)]
pub struct TurretAiData {
    /// Radians per frame.
    pub turn_rate: f32,
    pub pitch_rate: f32,
    pub natural_turret_angle: f32,
    pub natural_turret_pitch: f32,
    /// Indexed by [`WEAPON_SLOT_NAMES`].
    pub fire_angle_sweep: [f32; 3],
    pub sweep_speed_modifier: [f32; 3],
    pub fire_pitch: f32,
    pub min_pitch: f32,
    pub ground_unit_pitch: f32,
    /// Bits indexed by [`WEAPON_SLOT_NAMES`].
    pub weapon_slots: u32,
    pub allows_pitch: bool,
    pub min_idle_scan_angle: f32,
    pub max_idle_scan_angle: f32,
    /// Frames.
    pub min_idle_scan_interval: u32,
    pub max_idle_scan_interval: u32,
    pub recenter_time: u32,
    pub initially_disabled: bool,
    pub fires_while_turning: bool,
}

impl Default for TurretAiData {
    fn default() -> Self {
        Self {
            turn_rate: 0.01,
            pitch_rate: 0.01,
            natural_turret_angle: 0.0,
            natural_turret_pitch: 0.0,
            fire_angle_sweep: [0.0; 3],
            sweep_speed_modifier: [1.0; 3],
            fire_pitch: 0.0,
            min_pitch: 0.0,
            ground_unit_pitch: 0.0,
            weapon_slots: 0,
            allows_pitch: false,
            min_idle_scan_angle: 0.0,
            max_idle_scan_angle: 0.0,
            min_idle_scan_interval: 9_999_999,
            max_idle_scan_interval: 9_999_999,
            recenter_time: 60,
            initially_disabled: false,
            fires_while_turning: false,
        }
    }
}

/// A weapon slot name (`INI::scanIndexList` on the next token).
fn weapon_slot(ini: &mut Ini<'_>) -> IniResult<usize> {
    ini.parse_index_list(&WEAPON_SLOT_NAMES)
}

/// `TurretAIData::buildFieldParse`.
fn turret_field(ini: &mut Ini<'_>, turret: &mut TurretAiData, field: &[u8]) -> IniResult<()> {
    match field {
        b"TurretTurnRate" => turret.turn_rate = parse_angular_velocity_real(ini)?,
        b"TurretPitchRate" => turret.pitch_rate = parse_angular_velocity_real(ini)?,
        b"NaturalTurretAngle" => turret.natural_turret_angle = parse_angle_real(ini)?,
        b"NaturalTurretPitch" => turret.natural_turret_pitch = parse_angle_real(ini)?,
        b"FirePitch" => turret.fire_pitch = parse_angle_real(ini)?,
        b"MinPhysicalPitch" => turret.min_pitch = parse_angle_real(ini)?,
        b"GroundUnitPitch" => turret.ground_unit_pitch = parse_angle_real(ini)?,
        b"TurretFireAngleSweep" => {
            let slot = weapon_slot(ini)?;
            turret.fire_angle_sweep[slot] = parse_angle_real(ini)?;
        }
        b"TurretSweepSpeedModifier" => {
            let slot = weapon_slot(ini)?;
            turret.sweep_speed_modifier[slot] = ini.parse_real()?;
        }
        // `parseTWS`: one or more slots, added to those already set.
        b"ControlledWeaponSlots" => {
            let mut token = Some(ini.token(SEPS)?.to_vec());
            while let Some(name) = token {
                let Some(slot) = scan_index_list(&name, &WEAPON_SLOT_NAMES) else {
                    return Err(invalid(ini, "unknown weapon slot"));
                };
                turret.weapon_slots |= 1 << slot;
                token = ini.token_or_none(SEPS).map(<[u8]>::to_vec);
            }
        }
        b"AllowsPitch" => turret.allows_pitch = ini.parse_bool()?,
        b"MinIdleScanAngle" => turret.min_idle_scan_angle = parse_angle_real(ini)?,
        b"MaxIdleScanAngle" => turret.max_idle_scan_angle = parse_angle_real(ini)?,
        b"MinIdleScanInterval" => turret.min_idle_scan_interval = parse_duration_unsigned_int(ini)?,
        b"MaxIdleScanInterval" => turret.max_idle_scan_interval = parse_duration_unsigned_int(ini)?,
        b"RecenterTime" => turret.recenter_time = parse_duration_unsigned_int(ini)?,
        b"InitiallyDisabled" => turret.initially_disabled = ini.parse_bool()?,
        b"FiresWhileTurning" => turret.fires_while_turning = ini.parse_bool()?,
        _ => return Err(ini.unknown_field(field)),
    }
    Ok(())
}

/// `AIUpdateModuleData::parseTurret`: a block up to `End`; a second one
/// for the same turret is invalid.
fn turret(ini: &mut Ini<'_>, slot: &mut Option<TurretAiData>) -> IniResult<()> {
    if slot.is_some() {
        return Err(invalid(ini, "a second turret block"));
    }
    let mut turret = TurretAiData::default();
    ini.init_from_ini_any(&mut turret, turret_field)?;
    *slot = Some(turret);
    Ok(())
}

/// `AIUpdateModuleData`, which `AIUpdateInterface`, `TransportAIUpdate` and
/// `WanderAIUpdate` read, and which every AI data class starts from.
#[derive(Debug, Clone, PartialEq)]
pub struct AiUpdateModuleData {
    /// The object's `Locomotor` lines, indexed by [`LOCOMOTOR_SET_NAMES`]:
    /// locomotor name keys.
    pub locomotor_sets: [Vec<NameKey>; 8],
    /// Bits indexed by [`LOCOMOTOR_SET_NAMES`]: the sets the original's
    /// map holds, which includes any set named with only `None` (its
    /// emptiness check makes the entry).
    pub named_locomotor_sets: u8,
    /// `Turret` and `AltTurret`.
    pub turrets: [Option<TurretAiData>; 2],
    /// Bits indexed by [`AUTO_ACQUIRE_ENEMIES_NAMES`].
    pub auto_acquire_enemies_when_idle: u32,
    /// Frames.
    pub mood_attack_check_rate: u32,
    pub forbid_player_commands: bool,
    pub turrets_linked: bool,
}

impl Default for AiUpdateModuleData {
    fn default() -> Self {
        Self {
            locomotor_sets: Default::default(),
            named_locomotor_sets: 0,
            turrets: [None, None],
            auto_acquire_enemies_when_idle: 0,
            mood_attack_check_rate: 60,
            forbid_player_commands: false,
            turrets_linked: false,
        }
    }
}

impl AiUpdateModuleData {
    /// `AIUpdateModuleData::parseLocomotorSet`, the object's `Locomotor`
    /// field: a set name, then locomotor names (`None` skipped), each
    /// keyed and required to exist. Naming a set again is invalid except
    /// when creating overrides, and replaces the set.
    pub(crate) fn parse_locomotor_set(
        &mut self,
        ini: &mut Ini<'_>,
        refs: &mut ModuleRefs<'_>,
    ) -> IniResult<()> {
        let set = ini.parse_index_list(&LOCOMOTOR_SET_NAMES)?;
        self.named_locomotor_sets |= 1 << set;
        if !self.locomotor_sets[set].is_empty() && ini.load_type() != LoadType::CreateOverrides {
            return Err(invalid(ini, "a LocomotorSet named again"));
        }
        self.locomotor_sets[set].clear();
        let mut name = Some(ini.token(SEPS)?.to_vec());
        while let Some(locomotor) = name {
            if !locomotor.is_empty() && !locomotor.eq_ignore_ascii_case(b"None") {
                let key = refs.name_keys.name_to_key(&locomotor);
                if !refs.locomotors.templates.contains_key(&key) {
                    return Err(invalid(ini, "locomotor not found"));
                }
                self.locomotor_sets[set].push(key);
            }
            name = ini.token_or_none(SEPS).map(<[u8]>::to_vec);
        }
        Ok(())
    }
}

/// `AIUpdateModuleData`: `ModuleData`'s (empty) table, then its own.
pub(crate) fn ai_update_field(
    ini: &mut Ini<'_>,
    data: &mut AiUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"Turret" => turret(ini, &mut data.turrets[0])?,
        b"AltTurret" => turret(ini, &mut data.turrets[1])?,
        b"AutoAcquireEnemiesWhenIdle" => parse_bit_string32(
            ini,
            &AUTO_ACQUIRE_ENEMIES_NAMES,
            &mut data.auto_acquire_enemies_when_idle,
        )?,
        b"MoodAttackCheckRate" => data.mood_attack_check_rate = parse_duration_unsigned_int(ini)?,
        b"ForbidPlayerCommands" => data.forbid_player_commands = ini.parse_bool()?,
        b"TurretsLinked" => data.turrets_linked = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

data_class! {
    /// `DeployStyleAIUpdateModuleData`.
    DeployStyleAiUpdateModuleData, deploy_style_field: ai: AiUpdateModuleData = ai_update_field {
        unpack_time: u32 = 0,
        pack_time: u32 = 0,
        reset_turret_before_packing: bool = false,
        turrets_function_only_when_deployed: bool = false,
        turrets_must_center_before_packing: bool = false,
        manual_deploy_animations: bool = false,
    }
    |ini, data, _refs| {
        b"UnpackTime" => data.unpack_time = parse_duration_unsigned_int(ini)?,
        b"PackTime" => data.pack_time = parse_duration_unsigned_int(ini)?,
        b"ResetTurretBeforePacking" => data.reset_turret_before_packing = ini.parse_bool()?,
        b"TurretsFunctionOnlyWhenDeployed" => {
            data.turrets_function_only_when_deployed = ini.parse_bool()?
        },
        b"TurretsMustCenterBeforePacking" => {
            data.turrets_must_center_before_packing = ini.parse_bool()?
        },
        b"ManualDeployAnimations" => data.manual_deploy_animations = ini.parse_bool()?,
    }
}

data_class! {
    /// `AssaultTransportAIUpdateModuleData`.
    AssaultTransportAiUpdateModuleData, assault_transport_field: ai: AiUpdateModuleData = ai_update_field {
        members_get_healed_at_life_ratio: f32 = 0.0,
        clear_range_required_to_continue_attack_move: f32 = 50.0,
    }
    |ini, data, _refs| {
        b"MembersGetHealedAtLifeRatio" => data.members_get_healed_at_life_ratio = ini.parse_real()?,
        b"ClearRangeRequiredToContinueAttackMove" => {
            data.clear_range_required_to_continue_attack_move = ini.parse_real()?
        },
    }
}

data_class! {
    /// `MissileAIUpdateModuleData`.
    MissileAiUpdateModuleData, missile_field: ai: AiUpdateModuleData = ai_update_field {
        try_to_follow_target: bool = true,
        fuel_lifetime: u32 = 0,
        ignition_delay: u32 = 0,
        initial_velocity: f32 = 0.0,
        initial_distance: f32 = 0.0,
        dive_distance: f32 = 0.0,
        lock_distance: f32 = 75.0,
        ignition_fx: Option<NameKey> = None,
        use_weapon_speed: bool = false,
        detonate_on_no_fuel: bool = false,
        distance_scatter_when_jammed: f32 = 75.0,
        garrison_hit_kill_kind_of: u128 = 0,
        garrison_hit_kill_kind_of_not: u128 = 0,
        garrison_hit_kill_count: u32 = 0,
        garrison_hit_kill_fx: Option<NameKey> = None,
        detonate_calls_kill: bool = false,
        kill_self_delay: u32 = 3,
    }
    |ini, data, refs| {
        b"TryToFollowTarget" => data.try_to_follow_target = ini.parse_bool()?,
        b"FuelLifetime" => data.fuel_lifetime = parse_duration_unsigned_int(ini)?,
        b"IgnitionDelay" => data.ignition_delay = parse_duration_unsigned_int(ini)?,
        b"InitialVelocity" => data.initial_velocity = parse_velocity_real(ini)?,
        b"DistanceToTravelBeforeTurning" => data.initial_distance = ini.parse_real()?,
        b"DistanceToTargetBeforeDiving" => data.dive_distance = ini.parse_real()?,
        b"DistanceToTargetForLock" => data.lock_distance = ini.parse_real()?,
        b"IgnitionFX" => data.ignition_fx = refs.fx_list(ini)?,
        b"UseWeaponSpeed" => data.use_weapon_speed = ini.parse_bool()?,
        b"DetonateOnNoFuel" => data.detonate_on_no_fuel = ini.parse_bool()?,
        b"DistanceScatterWhenJammed" => data.distance_scatter_when_jammed = ini.parse_real()?,
        b"GarrisonHitKillRequiredKindOf" => kind_of(ini, &mut data.garrison_hit_kill_kind_of)?,
        b"GarrisonHitKillForbiddenKindOf" => {
            kind_of(ini, &mut data.garrison_hit_kill_kind_of_not)?
        },
        b"GarrisonHitKillCount" => data.garrison_hit_kill_count = ini.parse_unsigned_int()?,
        b"GarrisonHitKillFX" => data.garrison_hit_kill_fx = refs.fx_list(ini)?,
        b"DetonateCallsKill" => data.detonate_calls_kill = ini.parse_bool()?,
        b"KillSelfDelay" => data.kill_self_delay = parse_duration_unsigned_int(ini)?,
    }
}

data_class! {
    /// `SupplyTruckAIUpdateModuleData`.
    SupplyTruckAiUpdateModuleData, supply_truck_field: ai: AiUpdateModuleData = ai_update_field {
        max_boxes: i32 = 0,
        center_delay: u32 = 0,
        warehouse_delay: u32 = 0,
        warehouse_scan_distance: f32 = 100.0,
        supplies_depleted_voice: Vec<u8> = Vec::new(),
    }
    |ini, data, _refs| {
        b"MaxBoxes" => data.max_boxes = ini.parse_int()?,
        b"SupplyCenterActionDelay" => data.center_delay = parse_duration_unsigned_int(ini)?,
        b"SupplyWarehouseActionDelay" => data.warehouse_delay = parse_duration_unsigned_int(ini)?,
        b"SupplyWarehouseScanDistance" => data.warehouse_scan_distance = ini.parse_real()?,
        b"SuppliesDepletedVoice" => parse_audio_event_rts(ini, &mut data.supplies_depleted_voice)?,
    }
}

/// `ChinookAIUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct ChinookAiUpdateModuleData {
    pub supply: SupplyTruckAiUpdateModuleData,
    /// Per frame, as read; `None` until set. The original's default is
    /// half the gravity's magnitude per second, from `GameData.ini` (not
    /// yet ported); see [`ChinookAiUpdateModuleData::rappel_speed`].
    pub rappel_speed: Option<f32>,
    pub rope_drop_speed: f32,
    pub rope_name: Vec<u8>,
    pub rope_final_height: f32,
    pub rope_width: f32,
    pub rope_wobble_len: f32,
    pub rope_wobble_amp: f32,
    pub rope_wobble_rate: f32,
    pub rope_color: RgbColor,
    pub num_ropes: u32,
    /// Frames.
    pub per_rope_delay_min: u32,
    pub per_rope_delay_max: u32,
    pub min_drop_height: f32,
    pub wait_for_ropes_to_drop: bool,
    pub rotor_wash_particle_system: Vec<u8>,
    pub upgraded_supply_boost: i32,
}

impl Default for ChinookAiUpdateModuleData {
    fn default() -> Self {
        Self {
            supply: SupplyTruckAiUpdateModuleData::default(),
            rappel_speed: None,
            rope_drop_speed: 1e10,
            rope_name: b"GenericRope".to_vec(),
            rope_final_height: 0.0,
            rope_width: 0.5,
            rope_wobble_len: 10.0,
            rope_wobble_amp: 1.0,
            rope_wobble_rate: 0.1,
            rope_color: RgbColor {
                red: 0.9,
                green: 0.8,
                blue: 0.7,
            },
            num_ropes: 4,
            per_rope_delay_min: 0x7fff_ffff,
            per_rope_delay_max: 0x7fff_ffff,
            min_drop_height: 30.0,
            wait_for_ropes_to_drop: true,
            rotor_wash_particle_system: Vec::new(),
            upgraded_supply_boost: 0,
        }
    }
}

impl ChinookAiUpdateModuleData {
    /// The rappel speed per frame given `GlobalData::m_gravity` (per frame
    /// squared): as read, or `|gravity| * 30 * 0.5` as the original's
    /// constructor computes.
    pub fn rappel_speed(&self, gravity: f32) -> f32 {
        self.rappel_speed.unwrap_or(gravity.abs() * 30.0 * 0.5)
    }
}

/// `ChinookAIUpdateModuleData`: `SupplyTruckAIUpdateModuleData`'s tables,
/// then its own.
pub(crate) fn chinook_field(
    ini: &mut Ini<'_>,
    data: &mut ChinookAiUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if supply_truck_field(ini, &mut data.supply, refs, field)? {
        return Ok(true);
    }
    match field {
        b"RappelSpeed" => data.rappel_speed = Some(parse_velocity_real(ini)?),
        b"RopeDropSpeed" => data.rope_drop_speed = parse_velocity_real(ini)?,
        b"RopeName" => data.rope_name = ini.ascii_string(),
        b"RopeFinalHeight" => data.rope_final_height = ini.parse_real()?,
        b"RopeWidth" => data.rope_width = ini.parse_real()?,
        b"RopeWobbleLen" => data.rope_wobble_len = ini.parse_real()?,
        b"RopeWobbleAmplitude" => data.rope_wobble_amp = ini.parse_real()?,
        b"RopeWobbleRate" => data.rope_wobble_rate = parse_angular_velocity_real(ini)?,
        b"RopeColor" => data.rope_color = parse_rgb_color(ini)?,
        b"NumRopes" => data.num_ropes = ini.parse_unsigned_int()?,
        b"PerRopeDelayMin" => data.per_rope_delay_min = parse_duration_unsigned_int(ini)?,
        b"PerRopeDelayMax" => data.per_rope_delay_max = parse_duration_unsigned_int(ini)?,
        b"MinDropHeight" => data.min_drop_height = ini.parse_real()?,
        b"WaitForRopesToDrop" => data.wait_for_ropes_to_drop = ini.parse_bool()?,
        b"RotorWashParticleSystem" => data.rotor_wash_particle_system = ini.ascii_string(),
        b"UpgradedSupplyBoost" => data.upgraded_supply_boost = ini.parse_int()?,
        _ => return Ok(false),
    }
    Ok(true)
}

data_class! {
    /// `JetAIUpdateModuleData`.
    JetAiUpdateModuleData, jet_field: ai: AiUpdateModuleData = ai_update_field {
        out_of_ammo_damage_per_second: f32 = 0.0,
        needs_runway: bool = true,
        keeps_parking_space_when_airborne: bool = true,
        takeoff_dist_for_max_lift: f32 = 0.0,
        takeoff_pause: u32 = 0,
        min_height: f32 = 0.0,
        parking_offset: f32 = 0.0,
        sneaky_offset_when_attacking: f32 = 0.0,
        /// Indexed by [`LOCOMOTOR_SET_NAMES`].
        attacking_locomotor: usize = 0,
        attack_locomotor_persist_time: u32 = 0,
        attackers_miss_persist_time: u32 = 0,
        returning_locomotor: usize = 0,
        lockon_time: u32 = 0,
        lockon_cursor: Vec<u8> = Vec::new(),
        lockon_initial_dist: f32 = 100.0,
        lockon_freq: f32 = 0.5,
        /// The constructor's 720 is not converted to radians.
        lockon_angle_spin: f32 = 720.0,
        lockon_blinky: bool = false,
        return_to_base_idle_time: u32 = 0,
    }
    |ini, data, _refs| {
        b"OutOfAmmoDamagePerSecond" => {
            data.out_of_ammo_damage_per_second = ini.parse_percent_to_real()?
        },
        b"NeedsRunway" => data.needs_runway = ini.parse_bool()?,
        b"KeepsParkingSpaceWhenAirborne" => {
            data.keeps_parking_space_when_airborne = ini.parse_bool()?
        },
        b"TakeoffDistForMaxLift" => data.takeoff_dist_for_max_lift = ini.parse_percent_to_real()?,
        b"TakeoffPause" => data.takeoff_pause = parse_duration_unsigned_int(ini)?,
        b"MinHeight" => data.min_height = ini.parse_real()?,
        b"ParkingOffset" => data.parking_offset = ini.parse_real()?,
        b"SneakyOffsetWhenAttacking" => data.sneaky_offset_when_attacking = ini.parse_real()?,
        b"AttackLocomotorType" => {
            data.attacking_locomotor = ini.parse_index_list(&LOCOMOTOR_SET_NAMES)?
        },
        b"AttackLocomotorPersistTime" => {
            data.attack_locomotor_persist_time = parse_duration_unsigned_int(ini)?
        },
        b"AttackersMissPersistTime" => {
            data.attackers_miss_persist_time = parse_duration_unsigned_int(ini)?
        },
        b"ReturnForAmmoLocomotorType" => {
            data.returning_locomotor = ini.parse_index_list(&LOCOMOTOR_SET_NAMES)?
        },
        b"LockonTime" => data.lockon_time = parse_duration_unsigned_int(ini)?,
        b"LockonCursor" => data.lockon_cursor = ini.ascii_string(),
        b"LockonInitialDist" => data.lockon_initial_dist = ini.parse_real()?,
        b"LockonFreq" => data.lockon_freq = ini.parse_real()?,
        b"LockonAngleSpin" => data.lockon_angle_spin = parse_angle_real(ini)?,
        b"LockonBlinky" => data.lockon_blinky = ini.parse_bool()?,
        b"ReturnToBaseIdleTime" => {
            data.return_to_base_idle_time = parse_duration_unsigned_int(ini)?
        },
    }
}

data_class! {
    /// `DeliverPayloadAIUpdateModuleData`.
    DeliverPayloadAiUpdateModuleData, deliver_payload_field: ai: AiUpdateModuleData = ai_update_field {
        door_delay: u32 = 0,
        put_in_container_name: Vec<u8> = Vec::new(),
        max_distance_to_target: f32 = 0.0,
        max_number_attempts: i32 = 0,
        drop_delay: u32 = 0,
        drop_offset: Coord3D = Coord3D::default(),
        drop_variance: Coord3D = Coord3D::default(),
        delivery_decal: RadiusDecalTemplate = RadiusDecalTemplate::default(),
        delivery_decal_radius: f32 = 0.0,
    }
    |ini, data, _refs| {
        b"DoorDelay" => data.door_delay = parse_duration_unsigned_int(ini)?,
        b"PutInContainer" => data.put_in_container_name = ini.ascii_string(),
        b"DeliveryDistance" => data.max_distance_to_target = ini.parse_real()?,
        b"MaxAttempts" => data.max_number_attempts = ini.parse_int()?,
        b"DropDelay" => data.drop_delay = parse_duration_unsigned_int(ini)?,
        b"DropOffset" => data.drop_offset = parse_coord3d(ini)?,
        b"DropVariance" => data.drop_variance = parse_coord3d(ini)?,
        b"DeliveryDecal" => radius_decal::parse(ini, &mut data.delivery_decal)?,
        b"DeliveryDecalRadius" => data.delivery_decal_radius = ini.parse_real()?,
    }
}

data_class! {
    /// `HackInternetAIUpdateModuleData`.
    HackInternetAiUpdateModuleData, hack_internet_field: ai: AiUpdateModuleData = ai_update_field {
        unpack_time: u32 = 0,
        pack_time: u32 = 0,
        pack_unpack_variation_factor: f32 = 0.0,
        cash_update_delay: u32 = 0,
        cash_update_delay_fast: u32 = 0,
        regular_cash_amount: u32 = 0,
        veteran_cash_amount: u32 = 0,
        elite_cash_amount: u32 = 0,
        heroic_cash_amount: u32 = 0,
        xp_per_cash_update: u32 = 0,
    }
    |ini, data, _refs| {
        b"UnpackTime" => data.unpack_time = parse_duration_unsigned_int(ini)?,
        b"PackTime" => data.pack_time = parse_duration_unsigned_int(ini)?,
        b"PackUnpackVariationFactor" => data.pack_unpack_variation_factor = ini.parse_real()?,
        b"CashUpdateDelay" => data.cash_update_delay = parse_duration_unsigned_int(ini)?,
        b"CashUpdateDelayFast" => data.cash_update_delay_fast = parse_duration_unsigned_int(ini)?,
        b"RegularCashAmount" => data.regular_cash_amount = ini.parse_unsigned_int()?,
        b"VeteranCashAmount" => data.veteran_cash_amount = ini.parse_unsigned_int()?,
        b"EliteCashAmount" => data.elite_cash_amount = ini.parse_unsigned_int()?,
        b"HeroicCashAmount" => data.heroic_cash_amount = ini.parse_unsigned_int()?,
        b"XpPerCashUpdate" => data.xp_per_cash_update = ini.parse_unsigned_int()?,
    }
}

data_class! {
    /// `DozerAIUpdateModuleData`.
    DozerAiUpdateModuleData, dozer_field: ai: AiUpdateModuleData = ai_update_field {
        repair_health_percent_per_second: f32 = 0.0,
        /// Frames.
        bored_time: f32 = 0.0,
        bored_range: f32 = 0.0,
    }
    |ini, data, _refs| {
        b"RepairHealthPercentPerSecond" => {
            data.repair_health_percent_per_second = ini.parse_percent_to_real()?
        },
        b"BoredTime" => data.bored_time = parse_duration_real(ini)?,
        b"BoredRange" => data.bored_range = ini.parse_real()?,
    }
}

data_class! {
    /// `RailedTransportAIUpdateModuleData`.
    RailedTransportAiUpdateModuleData, railed_transport_field: ai: AiUpdateModuleData = ai_update_field {
        path_prefix_name: Vec<u8> = Vec::new(),
    }
    |ini, data, _refs| {
        b"PathPrefixName" => data.path_prefix_name = ini.ascii_string(),
    }
}

data_class! {
    /// `WorkerAIUpdateModuleData`.
    WorkerAiUpdateModuleData, worker_field: ai: AiUpdateModuleData = ai_update_field {
        max_boxes: i32 = 0,
        repair_health_percent_per_second: f32 = 0.0,
        /// Frames.
        bored_time: f32 = 0.0,
        bored_range: f32 = 0.0,
        center_delay: u32 = 0,
        warehouse_delay: u32 = 0,
        warehouse_scan_distance: f32 = 100.0,
        supplies_depleted_voice: Vec<u8> = Vec::new(),
        upgraded_supply_boost: i32 = 0,
    }
    |ini, data, _refs| {
        b"MaxBoxes" => data.max_boxes = ini.parse_int()?,
        b"RepairHealthPercentPerSecond" => {
            data.repair_health_percent_per_second = ini.parse_percent_to_real()?
        },
        b"BoredTime" => data.bored_time = parse_duration_real(ini)?,
        b"BoredRange" => data.bored_range = ini.parse_real()?,
        b"SupplyCenterActionDelay" => data.center_delay = parse_duration_unsigned_int(ini)?,
        b"SupplyWarehouseActionDelay" => data.warehouse_delay = parse_duration_unsigned_int(ini)?,
        b"SupplyWarehouseScanDistance" => data.warehouse_scan_distance = ini.parse_real()?,
        b"SuppliesDepletedVoice" => parse_audio_event_rts(ini, &mut data.supplies_depleted_voice)?,
        b"UpgradedSupplyBoost" => data.upgraded_supply_boost = ini.parse_int()?,
    }
}

/// `MAX_RUNWAYS`.
pub const MAX_RUNWAYS: usize = 2;

/// `RunwayDefinition`: bone names, kept as written.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunwayDefinition {
    /// `Runway<n>Spaces`: each line replaces the names.
    pub spaces_bone_names: Vec<Vec<u8>>,
    pub taxi_bone_names: Vec<Vec<u8>>,
    pub creation_bone_names: Vec<Vec<u8>>,
    /// Start and end bones.
    pub takeoff_bone_names: [Vec<u8>; 2],
    pub landing_bone_names: [Vec<u8>; 2],
    /// A particle system name, kept as written.
    pub catapult_particle_system: Vec<u8>,
}

/// `INI::parseAsciiStringVector`: the remaining tokens replace the list.
fn ascii_string_vector(ini: &mut Ini<'_>, list: &mut Vec<Vec<u8>>) {
    list.clear();
    while let Some(token) = ini.token_or_none(SEPS) {
        list.push(token.to_vec());
    }
}

/// `parseRunwayStrip`: up to two tokens, the start and end bones; a
/// missing token keeps that bone's name.
fn runway_strip(ini: &mut Ini<'_>, bones: &mut [Vec<u8>; 2]) {
    for bone in bones {
        let Some(token) = ini.token_or_none(SEPS) else {
            return;
        };
        *bone = token.to_vec();
    }
}

data_class! {
    /// `FlightDeckBehaviorModuleData`. Fields its constructor leaves unset
    /// start at zero.
    FlightDeckBehaviorModuleData, flight_deck_field: ai: AiUpdateModuleData = ai_update_field {
        runway_info: [RunwayDefinition; MAX_RUNWAYS] = Default::default(),
        /// `PayloadTemplate`, kept as written.
        thing_template_name: Vec<u8> = Vec::new(),
        /// `HealAmountPerSecond`.
        heal_amount: f32 = 0.0,
        approach_height: f32 = 0.0,
        landing_deck_height_offset: f32 = 0.0,
        /// `NumSpacesPerRunway`.
        num_rows: i32 = 0,
        /// `NumRunways`.
        num_cols: i32 = 0,
        /// Frames.
        cleanup_frames: u32 = 0,
        human_follow_frames: u32 = 0,
        replacement_frames: u32 = 0,
        dock_animation_frames: u32 = 0,
        launch_wave_frames: u32 = 0,
        launch_ramp_frames: u32 = 0,
        lower_ramp_frames: u32 = 0,
        catapult_fire_frames: u32 = 0,
    }
    |ini, data, _refs| {
        b"NumRunways" => data.num_cols = ini.parse_int()?,
        b"NumSpacesPerRunway" => data.num_rows = ini.parse_int()?,
        b"Runway1Spaces" => ascii_string_vector(ini, &mut data.runway_info[0].spaces_bone_names),
        b"Runway1Takeoff" => runway_strip(ini, &mut data.runway_info[0].takeoff_bone_names),
        b"Runway1Landing" => runway_strip(ini, &mut data.runway_info[0].landing_bone_names),
        b"Runway1Taxi" => ascii_string_vector(ini, &mut data.runway_info[0].taxi_bone_names),
        b"Runway1Creation" => ascii_string_vector(ini, &mut data.runway_info[0].creation_bone_names),
        b"Runway1CatapultSystem" => {
            data.runway_info[0].catapult_particle_system = particle_system(ini)?
        },
        b"Runway2Spaces" => ascii_string_vector(ini, &mut data.runway_info[1].spaces_bone_names),
        b"Runway2Takeoff" => runway_strip(ini, &mut data.runway_info[1].takeoff_bone_names),
        b"Runway2Landing" => runway_strip(ini, &mut data.runway_info[1].landing_bone_names),
        b"Runway2Taxi" => ascii_string_vector(ini, &mut data.runway_info[1].taxi_bone_names),
        b"Runway2Creation" => ascii_string_vector(ini, &mut data.runway_info[1].creation_bone_names),
        b"Runway2CatapultSystem" => {
            data.runway_info[1].catapult_particle_system = particle_system(ini)?
        },
        b"ApproachHeight" => data.approach_height = ini.parse_real()?,
        b"LandingDeckHeightOffset" => data.landing_deck_height_offset = ini.parse_real()?,
        b"HealAmountPerSecond" => data.heal_amount = ini.parse_real()?,
        b"ParkingCleanupPeriod" => data.cleanup_frames = parse_duration_unsigned_int(ini)?,
        b"HumanFollowPeriod" => data.human_follow_frames = parse_duration_unsigned_int(ini)?,
        b"PayloadTemplate" => data.thing_template_name = ini.ascii_string(),
        b"ReplacementDelay" => data.replacement_frames = parse_duration_unsigned_int(ini)?,
        b"DockAnimationDelay" => data.dock_animation_frames = parse_duration_unsigned_int(ini)?,
        b"LaunchWaveDelay" => data.launch_wave_frames = parse_duration_unsigned_int(ini)?,
        b"LaunchRampDelay" => data.launch_ramp_frames = parse_duration_unsigned_int(ini)?,
        b"LowerRampDelay" => data.lower_ramp_frames = parse_duration_unsigned_int(ini)?,
        b"CatapultFireDelay" => data.catapult_fire_frames = parse_duration_unsigned_int(ini)?,
    }
}
