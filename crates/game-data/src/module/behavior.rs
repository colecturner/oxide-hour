// Based on EA's PoisonedBehavior.cpp and .h, FireWeaponWhenDeadBehavior.h,
// CountermeasuresBehavior.h, DumbProjectileBehavior.cpp and .h,
// GenerateMinefieldBehavior.cpp and .h, GlobalData.cpp (the minefield
// defaults), SpawnBehavior.h, PropagandaTowerBehavior.cpp and .h and
// ParkingPlaceBehavior.h, BridgeBehavior.cpp and .h, MinefieldBehavior.cpp
// and .h, GameCommon.cpp (the relationship names), NeutronBlastBehavior.h
// and BunkerBusterBehavior.cpp and .h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Behavior module data: poisoning, weapons fired on death,
//! countermeasures, unguided projectiles, minefields, spawning, propaganda
//! parking, bridges, mines, neutron blasts and bunker busters.
use super::{die_mux_field, kind_of, upgrade_mux_field, DieMuxData, ModuleRefs, UpgradeMuxData};
use crate::fields::{
    parse_angle_real, parse_ascii_string_vector_append, parse_bit_string32,
    parse_damage_type_flags, parse_duration_unsigned_int, parse_velocity_real,
};
use iron_dunes_core::name_key::NameKey;
use iron_dunes_formats::ini::{Ini, IniErrorKind, IniResult, SEPS_COLON};

/// `PoisonedBehaviorModuleData`, in frames.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PoisonedBehaviorModuleData {
    pub poison_damage_interval: u32,
    pub poison_duration: u32,
}

/// `PoisonedBehaviorModuleData`: `UpdateModuleData`'s (empty) table, then
/// its own.
pub(crate) fn poisoned_field(
    ini: &mut Ini<'_>,
    data: &mut PoisonedBehaviorModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"PoisonDamageInterval" => data.poison_damage_interval = parse_duration_unsigned_int(ini)?,
        b"PoisonDuration" => data.poison_duration = parse_duration_unsigned_int(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `FireWeaponWhenDeadBehaviorModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FireWeaponWhenDeadBehaviorModuleData {
    pub upgrade_mux: UpgradeMuxData,
    pub initially_active: bool,
    pub die_mux: DieMuxData,
    /// A weapon name key; `None` when not found.
    pub death_weapon: Option<NameKey>,
}

/// `FireWeaponWhenDeadBehaviorModuleData`: `BehaviorModuleData`'s (empty)
/// table, its own, `UpgradeMuxData`'s, then `DieMuxData`'s.
pub(crate) fn fire_weapon_when_dead_field(
    ini: &mut Ini<'_>,
    data: &mut FireWeaponWhenDeadBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"StartsActive" => data.initially_active = ini.parse_bool()?,
        b"DeathWeapon" => data.death_weapon = refs.weapon(ini)?,
        _ => {
            return Ok(upgrade_mux_field(ini, &mut data.upgrade_mux, refs, field)?
                || die_mux_field(ini, &mut data.die_mux, field)?)
        }
    }
    Ok(true)
}

/// `CountermeasuresBehaviorModuleData`. `ReactionLaunchLatency`, which the
/// constructor leaves unset, starts at zero: module data comes from the
/// original's zeroing `operator new`.
#[derive(Debug, Clone, PartialEq)]
pub struct CountermeasuresBehaviorModuleData {
    pub upgrade_mux: UpgradeMuxData,
    pub flare_template_name: Vec<u8>,
    pub flare_bone_base_name: Vec<u8>,
    pub evasion_rate: f32,
    pub volley_size: u32,
    /// Radians.
    pub volley_arc_angle: f32,
    pub volley_velocity_factor: f32,
    /// Frames.
    pub frames_between_volleys: u32,
    pub number_of_volleys: u32,
    pub reload_frames: u32,
    pub missile_decoy_frames: u32,
    pub countermeasure_reaction_frames: u32,
    pub must_reload_at_airfield: bool,
}

impl Default for CountermeasuresBehaviorModuleData {
    fn default() -> Self {
        Self {
            upgrade_mux: UpgradeMuxData::default(),
            flare_template_name: Vec::new(),
            flare_bone_base_name: Vec::new(),
            evasion_rate: 0.0,
            volley_size: 0,
            volley_arc_angle: 0.0,
            volley_velocity_factor: 1.0,
            frames_between_volleys: 0,
            number_of_volleys: 0,
            reload_frames: 0,
            missile_decoy_frames: 0,
            countermeasure_reaction_frames: 0,
            must_reload_at_airfield: false,
        }
    }
}

/// `CountermeasuresBehaviorModuleData`: `UpdateModuleData`'s (empty)
/// table, its own, then `UpgradeMuxData`'s.
pub(crate) fn countermeasures_field(
    ini: &mut Ini<'_>,
    data: &mut CountermeasuresBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"FlareTemplateName" => data.flare_template_name = ini.ascii_string(),
        b"FlareBoneBaseName" => data.flare_bone_base_name = ini.ascii_string(),
        b"VolleySize" => data.volley_size = ini.parse_unsigned_int()?,
        b"VolleyArcAngle" => data.volley_arc_angle = parse_angle_real(ini)?,
        b"VolleyVelocityFactor" => data.volley_velocity_factor = ini.parse_real()?,
        b"DelayBetweenVolleys" => data.frames_between_volleys = parse_duration_unsigned_int(ini)?,
        b"NumberOfVolleys" => data.number_of_volleys = ini.parse_unsigned_int()?,
        b"ReloadTime" => data.reload_frames = parse_duration_unsigned_int(ini)?,
        b"EvasionRate" => data.evasion_rate = ini.parse_percent_to_real()?,
        b"MustReloadAtAirfield" => data.must_reload_at_airfield = ini.parse_bool()?,
        b"MissileDecoyDelay" => data.missile_decoy_frames = parse_duration_unsigned_int(ini)?,
        b"ReactionLaunchLatency" => {
            data.countermeasure_reaction_frames = parse_duration_unsigned_int(ini)?
        }
        _ => return upgrade_mux_field(ini, &mut data.upgrade_mux, refs, field),
    }
    Ok(true)
}

/// `DumbProjectileBehaviorModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct DumbProjectileBehaviorModuleData {
    /// The Bezier control points between firer and victim: heights above
    /// the highest terrain in between, and fractions along the line.
    pub first_height: f32,
    pub second_height: f32,
    pub first_percent_indent: f32,
    pub second_percent_indent: f32,
    /// Frames.
    pub max_lifespan: u32,
    pub tumble_randomly: bool,
    pub orient_to_flight_path: bool,
    pub detonate_calls_kill: bool,
    /// Read as unsigned into the original's `Int`.
    pub garrison_hit_kill_count: u32,
    /// Bits indexed by [`crate::thing::KIND_OF_NAMES`].
    pub garrison_hit_kill_kind_of: u128,
    pub garrison_hit_kill_kind_of_not: u128,
    /// An FX list name key; `None` when not found.
    pub garrison_hit_kill_fx: Option<NameKey>,
    /// Per frame.
    pub flight_path_adjust_dist_per_frame: f32,
}

impl Default for DumbProjectileBehaviorModuleData {
    fn default() -> Self {
        Self {
            first_height: 0.0,
            second_height: 0.0,
            first_percent_indent: 0.0,
            second_percent_indent: 0.0,
            // `DEFAULT_MAX_LIFESPAN`: `10 * LOGICFRAMES_PER_SECOND`.
            max_lifespan: 300,
            tumble_randomly: false,
            orient_to_flight_path: true,
            detonate_calls_kill: false,
            garrison_hit_kill_count: 0,
            garrison_hit_kill_kind_of: 0,
            garrison_hit_kill_kind_of_not: 0,
            garrison_hit_kill_fx: None,
            flight_path_adjust_dist_per_frame: 0.0,
        }
    }
}

/// `DumbProjectileBehaviorModuleData`: `UpdateModuleData`'s (empty) table,
/// then its own.
pub(crate) fn dumb_projectile_field(
    ini: &mut Ini<'_>,
    data: &mut DumbProjectileBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"MaxLifespan" => data.max_lifespan = parse_duration_unsigned_int(ini)?,
        b"TumbleRandomly" => data.tumble_randomly = ini.parse_bool()?,
        b"DetonateCallsKill" => data.detonate_calls_kill = ini.parse_bool()?,
        b"OrientToFlightPath" => data.orient_to_flight_path = ini.parse_bool()?,
        b"FirstHeight" => data.first_height = ini.parse_real()?,
        b"SecondHeight" => data.second_height = ini.parse_real()?,
        b"FirstPercentIndent" => data.first_percent_indent = ini.parse_percent_to_real()?,
        b"SecondPercentIndent" => data.second_percent_indent = ini.parse_percent_to_real()?,
        b"GarrisonHitKillRequiredKindOf" => kind_of(ini, &mut data.garrison_hit_kill_kind_of)?,
        b"GarrisonHitKillForbiddenKindOf" => kind_of(ini, &mut data.garrison_hit_kill_kind_of_not)?,
        b"GarrisonHitKillCount" => data.garrison_hit_kill_count = ini.parse_unsigned_int()?,
        b"GarrisonHitKillFX" => data.garrison_hit_kill_fx = refs.fx_list(ini)?,
        b"FlightPathAdjustDistPerSecond" => {
            data.flight_path_adjust_dist_per_frame = parse_velocity_real(ini)?
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `GenerateMinefieldBehaviorModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct GenerateMinefieldBehaviorModuleData {
    pub upgrade_mux: UpgradeMuxData,
    pub mine_name: Vec<u8>,
    pub mine_name_upgraded: Vec<u8>,
    pub mine_upgrade_trigger: Vec<u8>,
    /// An FX list name key; `None` when not found.
    pub gen_fx: Option<NameKey>,
    /// `DistanceAroundObject` and `MinesPerSquareFoot` as read. The
    /// constructor copies `GameData.ini`'s standard minefield distance and
    /// density, which is not yet ported; see
    /// [`GenerateMinefieldBehaviorModuleData::distance_around_object`] and
    /// [`GenerateMinefieldBehaviorModuleData::mines_per_square_foot`].
    pub distance_around_object: Option<f32>,
    pub mines_per_square_foot: Option<f32>,
    pub random_jitter: f32,
    pub skip_if_this_much_under_structure: f32,
    /// `GenerateOnlyOnDeath`.
    pub on_death: bool,
    pub border_only: bool,
    pub always_circular: bool,
    pub upgradable: bool,
    pub smart_border: bool,
    pub smart_border_skip_interior: bool,
}

impl Default for GenerateMinefieldBehaviorModuleData {
    fn default() -> Self {
        Self {
            upgrade_mux: UpgradeMuxData::default(),
            mine_name: Vec::new(),
            mine_name_upgraded: Vec::new(),
            mine_upgrade_trigger: Vec::new(),
            gen_fx: None,
            distance_around_object: None,
            mines_per_square_foot: None,
            random_jitter: 0.0,
            skip_if_this_much_under_structure: 0.33,
            on_death: false,
            border_only: true,
            always_circular: false,
            upgradable: false,
            smart_border: false,
            smart_border_skip_interior: true,
        }
    }
}

impl GenerateMinefieldBehaviorModuleData {
    /// The distance around the object, given
    /// `GlobalData::m_standardMinefieldDistance` (40 by default).
    pub fn distance_around_object(&self, standard_distance: f32) -> f32 {
        self.distance_around_object.unwrap_or(standard_distance)
    }

    /// The mine density, given `GlobalData::m_standardMinefieldDensity`
    /// (0.01 by default).
    pub fn mines_per_square_foot(&self, standard_density: f32) -> f32 {
        self.mines_per_square_foot.unwrap_or(standard_density)
    }
}

/// `GenerateMinefieldBehaviorModuleData`: `BehaviorModuleData`'s (empty)
/// table, its own, then `UpgradeMuxData`'s.
pub(crate) fn generate_minefield_field(
    ini: &mut Ini<'_>,
    data: &mut GenerateMinefieldBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"MineName" => data.mine_name = ini.ascii_string(),
        b"UpgradedMineName" => data.mine_name_upgraded = ini.ascii_string(),
        b"UpgradedTriggeredBy" => data.mine_upgrade_trigger = ini.ascii_string(),
        b"GenerationFX" => data.gen_fx = refs.fx_list(ini)?,
        b"DistanceAroundObject" => data.distance_around_object = Some(ini.parse_real()?),
        b"MinesPerSquareFoot" => data.mines_per_square_foot = Some(ini.parse_real()?),
        b"GenerateOnlyOnDeath" => data.on_death = ini.parse_bool()?,
        b"BorderOnly" => data.border_only = ini.parse_bool()?,
        b"SmartBorder" => data.smart_border = ini.parse_bool()?,
        b"SmartBorderSkipInterior" => data.smart_border_skip_interior = ini.parse_bool()?,
        b"AlwaysCircular" => data.always_circular = ini.parse_bool()?,
        b"Upgradable" => data.upgradable = ini.parse_bool()?,
        b"RandomJitter" => data.random_jitter = ini.parse_percent_to_real()?,
        b"SkipIfThisMuchUnderStructure" => {
            data.skip_if_this_much_under_structure = ini.parse_percent_to_real()?
        }
        _ => return upgrade_mux_field(ini, &mut data.upgrade_mux, refs, field),
    }
    Ok(true)
}

/// `SpawnBehaviorModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpawnBehaviorModuleData {
    pub spawn_number: i32,
    pub spawn_start_number: i32,
    /// Frames, read as an unsigned duration into the original's `Int`.
    pub spawn_replace_delay: u32,
    pub initial_burst: i32,
    /// `OneShot`.
    pub is_one_shot: bool,
    pub can_reclaim_orphans: bool,
    pub aggregate_health: bool,
    pub exit_by_budding: bool,
    pub spawned_require_spawner: bool,
    pub slaves_have_free_will: bool,
    /// `PropagateDamageTypesToSlavesWhenExisting`: bits indexed by
    /// [`crate::armor::DAMAGE_TYPE_NAMES`], none by default.
    pub damage_types_to_propagate_to_slaves: u64,
    /// `SpawnTemplateName`, each line adding its names.
    pub spawn_template_names: Vec<Vec<u8>>,
    pub die_mux: DieMuxData,
}

/// `SpawnBehaviorModuleData`: `BehaviorModuleData`'s (empty) table, its
/// own, then `DieMuxData`'s.
pub(crate) fn spawn_field(
    ini: &mut Ini<'_>,
    data: &mut SpawnBehaviorModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"SpawnNumber" => data.spawn_number = ini.parse_int()?,
        b"SpawnReplaceDelay" => data.spawn_replace_delay = parse_duration_unsigned_int(ini)?,
        b"OneShot" => data.is_one_shot = ini.parse_bool()?,
        b"CanReclaimOrphans" => data.can_reclaim_orphans = ini.parse_bool()?,
        b"AggregateHealth" => data.aggregate_health = ini.parse_bool()?,
        b"ExitByBudding" => data.exit_by_budding = ini.parse_bool()?,
        b"SpawnTemplateName" => {
            parse_ascii_string_vector_append(ini, &mut data.spawn_template_names)
        }
        b"SpawnedRequireSpawner" => data.spawned_require_spawner = ini.parse_bool()?,
        b"PropagateDamageTypesToSlavesWhenExisting" => {
            data.damage_types_to_propagate_to_slaves = parse_damage_type_flags(ini)?
        }
        b"InitialBurst" => data.initial_burst = ini.parse_int()?,
        b"SlavesHaveFreeWill" => data.slaves_have_free_will = ini.parse_bool()?,
        _ => return die_mux_field(ini, &mut data.die_mux, field),
    }
    Ok(true)
}

/// `PropagandaTowerBehaviorModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct PropagandaTowerBehaviorModuleData {
    pub scan_radius: f32,
    /// Frames.
    pub scan_delay: u32,
    /// Fractions of maximum health.
    pub auto_heal_percent_per_second: f32,
    pub upgraded_auto_heal_percent_per_second: f32,
    /// FX list name keys; `None` when not found.
    pub pulse_fx: Option<NameKey>,
    pub upgraded_pulse_fx: Option<NameKey>,
    pub upgrade_required: Vec<u8>,
    pub affects_self: bool,
}

impl Default for PropagandaTowerBehaviorModuleData {
    fn default() -> Self {
        Self {
            scan_radius: 1.0,
            scan_delay: 100,
            auto_heal_percent_per_second: 0.01,
            upgraded_auto_heal_percent_per_second: 0.02,
            pulse_fx: None,
            upgraded_pulse_fx: None,
            upgrade_required: Vec::new(),
            affects_self: false,
        }
    }
}

/// `PropagandaTowerBehaviorModuleData`: `UpdateModuleData`'s (empty) table,
/// then its own.
pub(crate) fn propaganda_tower_field(
    ini: &mut Ini<'_>,
    data: &mut PropagandaTowerBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"Radius" => data.scan_radius = ini.parse_real()?,
        b"DelayBetweenUpdates" => data.scan_delay = parse_duration_unsigned_int(ini)?,
        b"HealPercentEachSecond" => {
            data.auto_heal_percent_per_second = ini.parse_percent_to_real()?
        }
        b"UpgradedHealPercentEachSecond" => {
            data.upgraded_auto_heal_percent_per_second = ini.parse_percent_to_real()?
        }
        b"PulseFX" => data.pulse_fx = refs.fx_list(ini)?,
        b"UpgradeRequired" => data.upgrade_required = ini.ascii_string(),
        b"UpgradedPulseFX" => data.upgraded_pulse_fx = refs.fx_list(ini)?,
        b"AffectsSelf" => data.affects_self = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `ParkingPlaceBehaviorModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParkingPlaceBehaviorModuleData {
    /// `HealAmountPerSecond`.
    pub heal_amount: f32,
    pub num_rows: i32,
    pub num_cols: i32,
    pub approach_height: f32,
    pub landing_deck_height_offset: f32,
    pub has_runways: bool,
    pub park_in_hangars: bool,
}

/// `ParkingPlaceBehaviorModuleData`: `UpdateModuleData`'s (empty) table,
/// then its own.
pub(crate) fn parking_place_field(
    ini: &mut Ini<'_>,
    data: &mut ParkingPlaceBehaviorModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"NumRows" => data.num_rows = ini.parse_int()?,
        b"NumCols" => data.num_cols = ini.parse_int()?,
        b"ApproachHeight" => data.approach_height = ini.parse_real()?,
        b"LandingDeckHeightOffset" => data.landing_deck_height_offset = ini.parse_real()?,
        b"HasRunways" => data.has_runways = ini.parse_bool()?,
        b"ParkInHangars" => data.park_in_hangars = ini.parse_bool()?,
        b"HealAmountPerSecond" => data.heal_amount = ini.parse_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `TimeAndLocationInfo`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TimeAndLocationInfo {
    /// Frames.
    pub delay: u32,
    /// Empty for the object's position.
    pub bone_name: Vec<u8>,
}

/// `BridgeFXInfo` and `BridgeOCLInfo`: a list name key (`None` when not
/// found) and when and where it plays.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BridgeEffect {
    pub effect: Option<NameKey>,
    pub time_and_location_info: TimeAndLocationInfo,
}

/// `BridgeBehaviorModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct BridgeBehaviorModuleData {
    /// Per frame.
    pub lateral_scaffold_speed: f32,
    pub vertical_scaffold_speed: f32,
    /// `BridgeDieFX = FX:<list> Delay:<ms> [Bone:<name>]`, each line adding
    /// one.
    pub fx: Vec<BridgeEffect>,
    /// `BridgeDieOCL = OCL:<list> Delay:<ms> [Bone:<name>]`.
    pub ocl: Vec<BridgeEffect>,
}

impl Default for BridgeBehaviorModuleData {
    fn default() -> Self {
        Self {
            lateral_scaffold_speed: 1.0,
            vertical_scaffold_speed: 1.0,
            fx: Vec::new(),
            ocl: Vec::new(),
        }
    }
}

/// `BridgeBehaviorModuleData`: `BehaviorModuleData`'s (empty) table, then
/// its own.
pub(crate) fn bridge_field(
    ini: &mut Ini<'_>,
    data: &mut BridgeBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"LateralScaffoldSpeed" => data.lateral_scaffold_speed = parse_velocity_real(ini)?,
        b"VerticalScaffoldSpeed" => data.vertical_scaffold_speed = parse_velocity_real(ini)?,
        b"BridgeDieFX" => {
            bridge_label(ini, b"FX")?;
            let effect = refs.fx_list(ini)?;
            let time_and_location_info = time_and_location_info(ini)?;
            data.fx.push(BridgeEffect {
                effect,
                time_and_location_info,
            })
        }
        b"BridgeDieOCL" => {
            bridge_label(ini, b"OCL")?;
            let effect = refs.ocl(ini)?;
            let time_and_location_info = time_and_location_info(ini)?;
            data.ocl.push(BridgeEffect {
                effect,
                time_and_location_info,
            })
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// A label read up to a colon, matching in any case.
fn bridge_label(ini: &mut Ini<'_>, label: &[u8]) -> IniResult<()> {
    let token = ini.token(SEPS_COLON)?;
    if token.eq_ignore_ascii_case(label) {
        return Ok(());
    }
    let detail = format!(
        "expected {}, found {}",
        String::from_utf8_lossy(label),
        String::from_utf8_lossy(token)
    );
    Err(ini.error(IniErrorKind::InvalidData, detail))
}

/// `parseTimeAndLocationInfo`: `Delay:<ms>`, then an optional
/// `Bone:<name>`.
fn time_and_location_info(ini: &mut Ini<'_>) -> IniResult<TimeAndLocationInfo> {
    bridge_label(ini, b"Delay")?;
    let delay = parse_duration_unsigned_int(ini)?;
    let mut bone_name = Vec::new();
    if let Some(token) = ini.token_or_none(SEPS_COLON) {
        if !token.eq_ignore_ascii_case(b"Bone") {
            let detail = format!("expected Bone, found {}", String::from_utf8_lossy(token));
            return Err(ini.error(IniErrorKind::InvalidData, detail));
        }
        bone_name = ini.ascii_string();
    }
    Ok(TimeAndLocationInfo { delay, bone_name })
}

/// `TheRelationshipNames`, in `Relationship` order.
pub const RELATIONSHIP_NAMES: [&str; 3] = ["ENEMIES", "NEUTRAL", "ALLIES"];

/// `MinefieldBehaviorModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct MinefieldBehaviorModuleData {
    /// A weapon name key; `None` when not found.
    pub detonation_weapon: Option<NameKey>,
    /// Bits named by [`RELATIONSHIP_NAMES`]; enemies and neutrals by
    /// default.
    pub detonated_by: u32,
    pub stops_regen_after_creator_dies: bool,
    pub regenerates: bool,
    pub workers_detonate: bool,
    /// Frames; a second by default.
    pub creator_death_check_rate: u32,
    pub scoot_from_starting_point_time: u32,
    pub num_virtual_mines: u32,
    pub repeat_detonate_move_thresh: f32,
    /// `DegenPercentPerSecondAfterCreatorDies`: a fraction of maximum
    /// health.
    pub health_percent_to_drain_per_second: f32,
    /// `CreationList`: an object creation list name key; `None` when not
    /// found.
    pub ocl: Option<NameKey>,
}

impl Default for MinefieldBehaviorModuleData {
    fn default() -> Self {
        Self {
            detonation_weapon: None,
            detonated_by: 0b011,
            stops_regen_after_creator_dies: true,
            regenerates: false,
            workers_detonate: false,
            creator_death_check_rate: 30,
            scoot_from_starting_point_time: 0,
            num_virtual_mines: 1,
            repeat_detonate_move_thresh: 1.0,
            health_percent_to_drain_per_second: 0.0,
            ocl: None,
        }
    }
}

/// `MinefieldBehaviorModuleData`: `UpdateModuleData`'s (empty) table, then
/// its own.
pub(crate) fn minefield_field(
    ini: &mut Ini<'_>,
    data: &mut MinefieldBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"DetonationWeapon" => data.detonation_weapon = refs.weapon(ini)?,
        b"DetonatedBy" => parse_bit_string32(ini, &RELATIONSHIP_NAMES, &mut data.detonated_by)?,
        b"StopsRegenAfterCreatorDies" => data.stops_regen_after_creator_dies = ini.parse_bool()?,
        b"Regenerates" => data.regenerates = ini.parse_bool()?,
        b"WorkersDetonate" => data.workers_detonate = ini.parse_bool()?,
        b"CreatorDeathCheckRate" => {
            data.creator_death_check_rate = parse_duration_unsigned_int(ini)?
        }
        b"ScootFromStartingPointTime" => {
            data.scoot_from_starting_point_time = parse_duration_unsigned_int(ini)?
        }
        b"NumVirtualMines" => data.num_virtual_mines = ini.parse_unsigned_int()?,
        b"RepeatDetonateMoveThresh" => data.repeat_detonate_move_thresh = ini.parse_real()?,
        b"DegenPercentPerSecondAfterCreatorDies" => {
            data.health_percent_to_drain_per_second = ini.parse_percent_to_real()?
        }
        b"CreationList" => data.ocl = refs.ocl(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `NeutronBlastBehaviorModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct NeutronBlastBehaviorModuleData {
    pub blast_radius: f32,
    /// `AffectAirborne`.
    pub is_affect_airborne: bool,
    pub affect_allies: bool,
}

impl Default for NeutronBlastBehaviorModuleData {
    fn default() -> Self {
        Self {
            blast_radius: 10.0,
            is_affect_airborne: true,
            affect_allies: true,
        }
    }
}

/// `NeutronBlastBehaviorModuleData`: `UpdateModuleData`'s (empty) table,
/// then its own.
pub(crate) fn neutron_blast_field(
    ini: &mut Ini<'_>,
    data: &mut NeutronBlastBehaviorModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"BlastRadius" => data.blast_radius = ini.parse_real()?,
        b"AffectAirborne" => data.is_affect_airborne = ini.parse_bool()?,
        b"AffectAllies" => data.affect_allies = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `BunkerBusterBehaviorModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct BunkerBusterBehaviorModuleData {
    /// An upgrade name, kept as written.
    pub upgrade_required: Vec<u8>,
    /// FX list name keys; `None` when not found.
    pub detonation_fx: Option<NameKey>,
    pub crash_through_bunker_fx: Option<NameKey>,
    /// Frames; the constructor's 4 is a frame count too.
    pub crash_through_bunker_fx_frequency: u32,
    pub seismic_effect_radius: f32,
    pub seismic_effect_magnitude: f32,
    /// Weapon name keys; `None` when not found.
    pub shockwave_weapon: Option<NameKey>,
    pub occupant_damage_weapon: Option<NameKey>,
}

impl Default for BunkerBusterBehaviorModuleData {
    fn default() -> Self {
        Self {
            upgrade_required: Vec::new(),
            detonation_fx: None,
            crash_through_bunker_fx: None,
            crash_through_bunker_fx_frequency: 4,
            seismic_effect_radius: 140.0,
            seismic_effect_magnitude: 6.0,
            shockwave_weapon: None,
            occupant_damage_weapon: None,
        }
    }
}

/// `BunkerBusterBehaviorModuleData`: `UpdateModuleData`'s (empty) table,
/// then its own.
pub(crate) fn bunker_buster_field(
    ini: &mut Ini<'_>,
    data: &mut BunkerBusterBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"UpgradeRequired" => data.upgrade_required = ini.ascii_string(),
        b"DetonationFX" => data.detonation_fx = refs.fx_list(ini)?,
        b"CrashThroughBunkerFX" => data.crash_through_bunker_fx = refs.fx_list(ini)?,
        b"CrashThroughBunkerFXFrequency" => {
            data.crash_through_bunker_fx_frequency = parse_duration_unsigned_int(ini)?
        }
        b"SeismicEffectRadius" => data.seismic_effect_radius = ini.parse_real()?,
        b"SeismicEffectMagnitude" => data.seismic_effect_magnitude = ini.parse_real()?,
        b"ShockwaveWeaponTemplate" => data.shockwave_weapon = refs.weapon(ini)?,
        b"OccupantDamageWeaponTemplate" => data.occupant_damage_weapon = refs.weapon(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}
