// Based on EA's ObjectHelper.h, FiringTracker.cpp, the helper and module
// sources named below, and UpgradeModule.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The modules an object is made with, as far as their constructors are
//! ported.
use crate::body::{ActiveBody, BodyGlobals};
use crate::contain::TransportContain;
use crate::deposit::AutoDeposit;
use crate::locomotor::LocomotorSet;
use crate::minefield::{GenerateMinefield, Minefield};
use crate::ocl::OclUpdate;
use crate::pathfind::path::Path;
use crate::physics::Physics;
use crate::player::Player;
use crate::update::{Phase, UpdateSchedule, UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::UpgradeMux;
use oxide_hour_core::fast_math::{fast_float2long_round, fast_float_trunc};
use oxide_hour_core::random::Random;
use oxide_hour_data::locomotor::LocomotorStore;
use oxide_hour_data::module::{
    ActiveBodyModuleData, AiUpdateModuleData, ModuleData, SlowDeathBehaviorModuleData,
    TurretAiData, MODULEINTERFACE_UPDATE, MODULEINTERFACE_UPGRADE,
};
use oxide_hour_data::thing::{GeometryInfo, ModuleNugget, ThingTemplate};
use std::io;

// `FireOCLAfterWeaponCooldownUpdate` lives beside this file; declaring it
// here keeps the module list in `lib.rs` untouched.
#[path = "fire_ocl.rs"]
pub(crate) mod fire_ocl;

// `SpyVisionUpdate`'s state and functions live beside this file; declaring
// it here keeps the module list in `lib.rs` untouched. The module is public
// so the focused regression tests can drive its update entry point.
#[path = "spy_vision.rs"]
pub mod spy_vision;

/// The helper modules the `Object` constructor puts before the template's
/// behavior modules, in that order, with their module tags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Helper {
    /// `ObjectSMCHelper`, on every object.
    SpecialModelCondition,
    /// `StatusDamageHelper`, unless the template has an `InactiveBody`.
    StatusDamage,
    /// `SubdualDamageHelper`, unless the template has an `InactiveBody`.
    SubdualDamage,
    /// `ObjectRepulsorHelper`, when the AI enables repulsors and the
    /// template is `CAN_BE_REPULSED`.
    Repulsor,
    /// `ObjectDefectionHelper`, unless the template is `SHRUBBERY`.
    Defection,
    /// `ObjectWeaponStatusHelper`, `FiringTracker` and
    /// `TempWeaponBonusHelper`, when the template can have a weapon.
    WeaponStatus,
    FiringTracker,
    TempWeaponBonus,
}

impl Helper {
    /// The helper's class.
    pub fn class_name(self) -> &'static [u8] {
        match self {
            Self::SpecialModelCondition => b"ObjectSMCHelper",
            Self::StatusDamage => b"StatusDamageHelper",
            Self::SubdualDamage => b"SubdualDamageHelper",
            Self::Repulsor => b"ObjectRepulsorHelper",
            Self::Defection => b"ObjectDefectionHelper",
            Self::WeaponStatus => b"ObjectWeaponStatusHelper",
            Self::FiringTracker => b"FiringTracker",
            Self::TempWeaponBonus => b"TempWeaponBonusHelper",
        }
    }

    /// The module tag the helper's static module data names.
    pub fn tag(self) -> &'static [u8] {
        match self {
            Self::SpecialModelCondition => b"ModuleTag_SMCHelper",
            Self::StatusDamage => b"ModuleTag_StatusDamageHelper",
            Self::SubdualDamage => b"ModuleTag_SubdualDamageHelper",
            Self::Repulsor => b"ModuleTag_RepulsorHelper",
            Self::Defection => b"ModuleTag_DefectionHelper",
            Self::WeaponStatus => b"ModuleTag_WeaponStatusHelper",
            Self::FiringTracker => b"ModuleTag_FiringTrackerHelper",
            Self::TempWeaponBonus => b"ModuleTag_TempWeaponBonusHelper",
        }
    }
}

/// What a module is: a helper, or one of the template's behavior modules
/// (an index into its `behavior_modules`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleKind {
    Helper(Helper),
    Behavior(usize),
}

/// A module's own state.
#[derive(Debug, Clone, PartialEq)]
pub enum ModuleState {
    /// A helper, whose state is not modelled yet.
    Helper,
    /// `TempWeaponBonusHelper`'s `m_currentBonus` and `m_frameToRemove`.
    TempWeaponBonus {
        /// `WEAPONBONUSCONDITION_INVALID` (-1) when none is granted.
        current_bonus: i32,
        frame_to_remove: u32,
    },
    /// `GrantStealthBehavior`'s `m_currentScanRadius`.
    GrantStealth {
        current_scan_radius: f32,
    },
    /// `OverchargeBehavior`'s `m_overchargeActive`.
    Overcharge {
        active: bool,
    },
    /// `PowerPlantUpdate`'s `m_extended`.
    PowerPlant {
        extended: bool,
    },
    /// `ProneUpdate`'s `m_proneFrames`.
    Prone {
        frames: i32,
    },
    /// `SubdualDamageHelper`, once told of subdual damage.
    SubdualDamageHelper {
        healing_step_countdown: i32,
    },
    /// `ProjectileStreamUpdate`, once told of a projectile.
    ProjectileStream(Box<crate::projectile::ProjectileStream>),
    /// `SpyVisionUpdate`'s timers, active flag and the partition looks it
    /// added for the spying player.
    SpyVision(Box<spy_vision::SpyVision>),
    /// A behavior module whose constructor is not ported yet: its
    /// schedule is only what `registerObject` gives a module that sets
    /// none.
    Unported,
    /// A behavior module whose constructor sets its wake frame (and
    /// perhaps object status) and draws nothing: its schedule is ported,
    /// its own state is not.
    Scheduled,
    /// `RadiusDecalUpdate`'s `m_killWhenNoLongerAttacking`. Its decal is
    /// the client's; only whether it was made decides the wake frame.
    RadiusDecal {
        kill_when_no_longer_attacking: bool,
    },
    /// `BunkerBusterBehavior`'s `m_victimID`: the victim the update first
    /// saw, kept after the idle state clears the AI's current victim.
    BunkerBuster {
        victim: crate::object::ObjectId,
    },
    Production(Box<crate::production::Production>),
    /// `CaveContain`'s state, with `OpenContain`'s door.
    Cave(crate::contain::CaveState),
    /// `CommandButtonHuntUpdate`'s `m_commandButton`.
    CommandButtonHunt {
        button: Option<usize>,
    },
    /// `BridgeBehavior`'s `m_towerID` and `m_deathFrame`.
    Bridge {
        towers: [crate::object::ObjectId; 4],
        death_frame: u32,
    },
    /// `BridgeTowerBehavior`'s `m_bridgeID` and `m_type`.
    BridgeTower {
        bridge: crate::object::ObjectId,
        tower_type: u8,
    },
    /// `WaveGuideUpdate`'s moving wave.
    WaveGuide(Box<crate::wave_guide::WaveGuide>),
    /// `DynamicGeometryInfoUpdate`'s transition, also the firestorm
    /// subclass's.
    DynamicGeometry(crate::frame_updates::DynamicGeometry),
    /// `HijackerUpdate`'s ride in a hijacked vehicle.
    Hijacker(crate::collide::HijackerRide),
    /// `StatusDamageHelper`'s status and clear frame.
    StatusDamage(crate::status_damage::StatusDamageHelper),
    Poisoned(crate::poison::PoisonedState),
    Flammable(crate::flammable::Flammable),
    MissileLauncher(crate::special_power::MissileLauncherState),
    SlowDeath(crate::slow_death::SlowDeathState),
    AutoHeal {
        soonest_heal_frame: u32,
        stopped: bool,
    },
    Horde {
        in_horde: bool,
        has_flag: bool,
        last_horde_refresh_frame: u32,
        true_horde_member: bool,
    },
    StealthDetector {
        enabled: bool,
    },
    /// `AnimationSteeringUpdate`: the turn's model condition as a bit
    /// (none for `MODELCONDITION_INVALID`, going straight), and the
    /// frame it may next change.
    AnimationSteering {
        current_turn_anim: u128,
        next_transition_frame: u32,
    },
    EnemyNear {
        enemy_near: bool,
        enemy_scan_delay: u32,
    },
    /// `FireWeaponUpdate`'s `m_weapon` and `m_initialDelayFrame`.
    FireWeapon {
        weapon: Option<crate::weapon::Weapon>,
        initial_delay_frame: u32,
    },
    /// `FireWeaponWhenDamagedBehavior`'s reaction and continuous weapons,
    /// each by the body's damage state.
    FireWhenDamaged {
        reaction: Box<[Option<crate::weapon::Weapon>; 4]>,
        continuous: Box<[Option<crate::weapon::Weapon>; 4]>,
    },
    /// `PilotFindVehicleUpdate`'s `m_didMoveToBase`.
    PilotFindVehicle {
        did_move_to_base: bool,
    },
    Checkpoint {
        ally_near: bool,
        enemy_near: bool,
        enemy_scan_delay: u32,
        max_minor_radius: f32,
    },
    /// `AIUpdateInterface` and the modules derived from it.
    Ai(Box<AiState>),
    MobMemberSlaved {
        frames_to_wait: i32,
        /// Red, green and blue, each from 0.2 to 0.4.
        personal_color: [f32; 3],
        is_self_tasking: bool,
        /// `m_catchUpCrisisTimer`.
        catch_up_crisis_timer: u32,
        /// `m_slaver`, set as it is enslaved.
        slaver: crate::object::ObjectId,
        /// `m_primaryVictimID`: the nexus's last current victim, kept
        /// until the nexus idles.
        primary_victim: crate::object::ObjectId,
    },
    ParachuteContain(Box<crate::parachute::Parachute>),
    /// `DeletionUpdate` and `LifetimeUpdate`: the frame the object goes.
    Deletion {
        die_frame: u32,
    },
    Lifetime {
        die_frame: u32,
    },
    /// `StickyBombUpdate`: `m_targetID`, and the `m_dieFrame` and
    /// `m_nextPingFrame` of a timer.
    StickyBomb {
        target: crate::object::ObjectId,
        die_frame: u32,
        next_ping_frame: u32,
    },
    BoneFx(crate::bonefx::BoneFx),
    BattlePlan(crate::battle_plan::BattlePlan),
    Railroad(Box<crate::railroad::Railroad>),
    /// `ToppleUpdate`'s fall.
    Topple(crate::topple::Topple),
    /// `StructureCollapseUpdate`'s fall.
    StructureCollapse(Box<crate::death::StructureCollapse>),
    /// `StructureToppleUpdate`'s fall.
    StructureTopple(Box<crate::structure_topple::StructureTopple>),
    /// `TensileFormationUpdate`'s springy formation.
    TensileFormation(Box<crate::tensile::TensileFormation>),
    /// A special power module's timer.
    SpecialPower(crate::special_power::SpecialPowerTimer),
    /// `ParticleUplinkCannonUpdate`.
    Uplink(crate::special_power::Uplink),
    /// `SpectreGunshipUpdate`.
    Spectre(Box<crate::spectre::Gunship>),
    /// `SpectreGunshipDeploymentUpdate`.
    SpectreDeployment(Box<crate::spectre::Deployment>),
    /// `PropagandaTowerBehavior`.
    PropagandaTower(crate::propaganda::PropagandaTower),
    /// `QueueProductionExitUpdate`: the frames until it is free to exit
    /// again, and the units still to burst out without a delay. No rally
    /// point is set as a game starts.
    QueueExit {
        current_delay: u32,
        current_burst_count: u32,
    },
    Spawn(Box<crate::spawn::Spawn>),
    SpawnPointExit(Box<crate::spawn::SpawnPointExit>),
    /// `OpenContain`'s `m_doorCloseCountdown`, for the containers whose
    /// other state is not kept yet: garrisons, heal containers and
    /// tunnels. `condition_state` is `m_conditionState`, the model
    /// condition `monitorConditionChanges` last saw; only a heal
    /// container's update keeps it.
    OpenContain {
        door_close_countdown: u32,
        condition_state: u128,
    },
    /// `SlavedUpdate`: its slaver, its guard point's offset from it, its
    /// wait, and its repair state (`REPAIRSTATE_NONE`, 0, until it
    /// repairs).
    Slaved {
        slaver: crate::object::ObjectId,
        guard_point_offset: [f32; 3],
        frames_to_wait: i32,
        repair_state: i32,
        repairing: bool,
    },
    DemoTrap(crate::demo_trap::DemoTrap),
    ShroudRange(Box<crate::shroud_range::ShroudRange>),
    Countermeasures(Box<crate::countermeasures::Countermeasures>),
    /// `AutoFindHealingUpdate`'s `m_nextScanFrames`.
    AutoFindHealing {
        next_scan_frames: i32,
    },
    Stealth {
        stealth_allowed_frame: u32,
        enabled: bool,
        /// `m_detectionExpiresFrame` and `m_nextBlackMarketCheckFrame`.
        detection_expires_frame: u32,
        next_black_market_check_frame: u32,
        /// `m_framesGranted`: what is left of temporary stealth.
        frames_granted: u32,
        /// `m_disguiseAsTemplate` and `m_disguiseAsPlayerIndex`, -1 for
        /// no disguise ever.
        disguise_as_template: Option<usize>,
        disguise_as_player_index: i32,
        transitioning_to_disguise: bool,
        disguised: bool,
        disguise_transition_frames: u32,
        disguise_halfpoint_reached: bool,
        /// The template of the drawable `changeVisualDisguise` bound to the
        /// object while it is disguised: bones, barrels and launch points
        /// are asked of the drawable, so they are that template's. `None`
        /// for the object's own.
        drawable_template: Option<usize>,
    },
    /// `ParkingPlaceBehavior`.
    ParkingPlace(ParkingPlace),
    /// `PointDefenseLaserUpdate`.
    PointDefenseLaser {
        best_target: crate::object::ObjectId,
        in_range: bool,
        next_scan_frames: i32,
        next_shot_available_in_frames: i32,
    },
    /// `SpecialAbilityUpdate`.
    SpecialAbility(Box<crate::special_ability::SpecialAbility>),
    /// `CleanupHazardUpdate`.
    CleanupHazard {
        best_target: crate::object::ObjectId,
        next_scan_frames: i32,
        next_shot_available_in_frames: i32,
        in_range: bool,
        move_range: f32,
        pos: [f32; 3],
    },
    /// `RadarUpdate`.
    Radar {
        radar_active: bool,
        extend_done_frame: u32,
        extend_complete: bool,
    },
    /// `DockUpdate` on a supply warehouse or center.
    Dock(Box<crate::dock::Dock>),
    /// A create module's `CreateModule` part: `GrantUpgradeCreate`,
    /// `LockWeaponCreate` and `SupplyCenterCreate`.
    Create {
        need_to_run_on_build_complete: bool,
    },
    /// `ActiveBody` and the bodies derived from it.
    ActiveBody(ActiveBody),
    /// `InactiveBody`, which has no health, and its `m_dieCalled`.
    InactiveBody {
        die_called: bool,
    },
    Overlord(Box<TransportContain>),
    /// `TransportContain`.
    Transport(Box<TransportContain>),
    /// `GarrisonContain`.
    Garrison(Box<crate::contain::GarrisonState>),
    GenerateMinefield(Box<GenerateMinefield>),
    /// `RebuildHoleBehavior`'s state.
    RebuildHole(crate::rebuild_hole::RebuildHole),
    Minefield(Box<Minefield>),
    DumbProjectile(Box<crate::projectile::DumbProjectile>),
    /// `HeightDieUpdate`'s timer, last position and death flag.
    HeightDie(crate::projectile::HeightDieState),
    /// `SmartBombTargetHomingUpdate`'s `m_targetReceived` and `m_target`.
    SmartBombTargetHoming {
        target_received: bool,
        target: [f32; 3],
    },
    /// `NeutronMissileUpdate`'s flight.
    NeutronMissile(Box<crate::ai::missile::NeutronMissile>),
    Physics(Box<Physics>),
    AutoDeposit(AutoDeposit),
    Ocl(OclUpdate),
    FireOclAfterWeaponCooldown(fire_ocl::FireOclAfterWeaponCooldown),
    Emp {
        current_scale: f32,
        die_frame: u32,
        tint_env_play_frame: u32,
        tint_env_fade_frames: u32,
        target_scale: f32,
    },
    /// `LeafletDropBehavior`'s `m_startFrame` and `m_fxFired`.
    Leaflet {
        start_frame: u32,
        fx_fired: bool,
    },
}

/// What module constructors change on the object being made.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ObjectChanges {
    /// `getHulkMaxLifetimeOverride`, for a hulk.
    pub(crate) hulk_lifetime: Option<u32>,
    /// Status bits set, indexed by `OBJECT_STATUS_NAMES`.
    pub status: u128,
    /// The last orientation set, not yet normalized.
    pub orientation: Option<f32>,
    /// `setGeometryInfoZ`, from a body made as rubble.
    pub max_height_above_position: Option<f32>,
    /// `setEffectivelyDead(true)`, from an `InactiveBody`.
    pub effectively_dead: bool,
    /// Weapon set flags set, indexed by `WEAPON_SET_NAMES`.
    pub weapon_set_flags: u32,
    /// A constructor made a pathfinder wall from the object's footprint
    /// while it was still at the origin.
    pub pathfind_wall: bool,
}

/// `WEAPONSET_MINE_CLEARING_DETAIL`.
pub(crate) const WEAPONSET_MINE_CLEARING_DETAIL: u32 = 1 << 8;

/// `DozerPrimaryIdleState`, the first state of the dozer's primary
/// machine, which its constructor makes.
#[derive(Debug, Clone, PartialEq)]
pub struct DozerIdle {
    /// `m_idleTooLongTimestamp`: when it last did something.
    pub idle_too_long_timestamp: u32,
    /// `m_isMarkedAsIdle`: listed with the user interface's idle workers.
    pub is_marked_as_idle: bool,
    pub idle_player_number: i32,
    /// `m_task[DOZER_TASK_BUILD]` and its dock points, once it has one.
    pub build_task: Option<DozerBuildTask>,
    /// `m_task[DOZER_TASK_REPAIR]` and its dock points, once it has one.
    pub repair_task: Option<DozerRepairTask>,
    /// The primary machine's current state.
    pub primary: DozerPrimary,
    /// The action machine's goal object and position.
    pub goal: crate::object::ObjectId,
    pub goal_position: [f32; 3],
}

/// `DozerPrimaryStateMachine`'s states that are ported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DozerPrimary {
    Idle,
    /// `DozerActionState` for `DOZER_TASK_BUILD`, in its action machine's
    /// state.
    Build(DozerAction),
    /// `DozerActionState` for `DOZER_TASK_REPAIR`, in its action machine's
    /// state.
    Repair(DozerAction),
}

/// `DozerActionStateMachine`'s states, with its build sub task for the
/// last one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DozerAction {
    PickActionPos,
    MoveToActionPos,
    /// `DOZER_SELECT_BUILD_DOCK_LOCATION`.
    SelectBuildDock,
    /// `DOZER_MOVING_TO_BUILD_DOCK_LOCATION`.
    MovingToBuildDock,
    /// `DOZER_DO_BUILD_AT_DOCK`.
    BuildAtDock,
    /// `DOZER_ACTION_DO_ACTION` for a repair, which has no dock sub task.
    RepairAtDock,
}

/// A dozer's `DOZER_TASK_BUILD`: its target and the frame of the order,
/// and where it starts, works and ends up.
#[derive(Debug, Clone, PartialEq)]
pub struct DozerBuildTask {
    pub target: crate::object::ObjectId,
    pub order_frame: u32,
    pub dock_start: [f32; 3],
    pub dock_action: [f32; 3],
    pub dock_end: [f32; 3],
}

/// A dozer's `DOZER_TASK_REPAIR`: the same task record and dock points as
/// a build, but with no builder and no dock sub task. The original keeps
/// one task array for both.
pub type DozerRepairTask = DozerBuildTask;

/// `OBJECT_STATUS_PARACHUTING`, `OBJECT_STATUS_CAN_STEALTH` and
/// `OBJECT_STATUS_NO_ATTACK_FROM_AI`.
const OBJECT_STATUS_PARACHUTING: u128 = 1 << 8;
const OBJECT_STATUS_CAN_STEALTH: u128 = 1 << 18;
const OBJECT_STATUS_NO_ATTACK_FROM_AI: u128 = 1 << 26;

/// Behavior modules whose constructors only set a wake frame: next frame
/// or never. (`MinefieldBehavior` also wakes next frame, and the slow
/// death modules never.)
const WAKE_NEXT_FRAME_MODULES: [&[u8]; 2] = [b"TechBuildingBehavior", b"WeaponBonusUpdate"];
const SLEEP_FOREVER_MODULES: [&[u8]; 6] = [
    b"DefaultProductionExitUpdate",
    b"FireSpreadUpdate",
    b"NeutronBlastBehavior",
    b"PowerPlantUpdate",
    b"SupplyCenterProductionExitUpdate",
    b"SupplyWarehouseCripplingBehavior",
];

/// `calcSleepDelay` of `DeletionUpdate` and `LifetimeUpdate`: a logic
/// random delay of at least a frame.
fn calc_sleep_delay(min: u32, max: u32, random: &mut Random) -> u32 {
    (random.inclusive_i32(min as i32, max as i32) as u32).max(1)
}

/// `REAL_TO_UNSIGNEDINT`: through a float, truncated, then rounded.
fn real_to_unsigned_int(value: f32) -> u32 {
    fast_float2long_round(fast_float_trunc(value)) as u32
}

/// `FAST_AS_POSSIBLE`.
pub const FAST_AS_POSSIBLE: f32 = 999_999.0;

/// The parts of `AIUpdateInterface` its constructor sets that are ported.
#[derive(Debug, Clone, PartialEq)]
pub struct AiState {
    /// `m_turretAI`, the main turret then the alternate one.
    pub turrets: [Option<Turret>; 2],
    pub locomotor_set: LocomotorSet,
    /// `m_curLocomotorSet`, an index into `LOCOMOTOR_SET_NAMES`; `None`
    /// is `LOCOMOTORSET_INVALID`, when the template names no normal set.
    pub current_locomotor_set: Option<usize>,
    /// `m_stateMachine`, made by `onObjectCreated`.
    pub machine: Option<AiMachine>,
    /// `m_nextMoodCheckTime` and `m_randomlyOffsetMoodCheck`.
    pub next_mood_check_time: u32,
    pub randomly_offset_mood_check: bool,
    /// `m_attitude`, an `AttitudeType` (`AI_NORMAL`, 0, at first).
    pub attitude: i32,
    pub is_recruitable: bool,
    /// `m_upgradedLocomotors`.
    pub upgraded_locomotors: bool,
    /// `m_curLocomotor`, an index into the set's locomotors.
    pub current_locomotor: Option<usize>,
    /// `m_attackInfo`, an index into the script engine's sets.
    pub attack_info: Option<usize>,
    /// `m_areaToGuard`, an index into the map's polygon triggers.
    pub area_to_guard: Option<usize>,
    /// `m_guardTargetType[2]`: a guard command fills `[1]` when it is
    /// `GUARDTARGET_NONE`, else `[0]`; a guard state's `onExit`
    /// (`clearGuardTargetType`) moves `[0]` into `[1]`, and
    /// `AIGuardState::onEnter` guards what `[1]` names.
    pub guard_target_types: [GuardTargetType; 2],
    /// `m_locationToGuard`: a position guard's spot, or a guarded area's
    /// center. Kept after the guard ends.
    pub location_to_guard: [f32; 3],
    /// `m_objectToGuard`. Kept after the guard ends.
    pub object_to_guard: crate::object::ObjectId,
    /// Whether `current_locomotor` is known: not when the pathfinder's
    /// cell that picked it was unknown.
    pub current_locomotor_known: bool,
    /// `m_pathfindGoalCell`, `[-1, -1]` for none.
    pub pathfind_goal_cell: [i32; 2],
    /// `m_pathfindCurCell`, the cell the unit stands on, `[-1, -1]` for
    /// none.
    pub pathfind_cur_cell: [i32; 2],
    /// The object's `m_destinationLayer`, which its constructor leaves
    /// unset: `None` until a goal sets it.
    pub destination_layer: Option<u8>,
    /// `m_isBlocked` and `m_blockedFrames`.
    pub is_blocked: bool,
    pub blocked_frames: u32,
    /// `m_curMaxBlockedSpeed`.
    pub cur_max_blocked_speed: f32,
    /// `m_isBlockedAndStuck`.
    pub is_blocked_and_stuck: bool,
    /// `m_isAiDead`.
    pub is_ai_dead: bool,
    /// `m_isMoving` and `m_movementComplete`, which the move states set.
    pub is_moving: bool,
    pub movement_complete: bool,
    /// The path request: `m_waitingForPath`, `m_requestedDestination`
    /// and `m_isFinalGoal`, with `m_pathTimestamp`, when the last path
    /// was made, and `m_queueForPathFrame`, when to queue again (0 for
    /// never).
    pub waiting_for_path: bool,
    pub requested_destination: [f32; 3],
    pub is_final_goal: bool,
    /// `m_isAttackPath` and `m_requestedVictimID`.
    pub is_attack_path: bool,
    pub requested_victim: crate::object::ObjectId,
    /// `m_isSafePath`, and `m_repulsor1` and `m_repulsor2`, the path's latest
    /// repulsor and the one before it.
    pub is_safe_path: bool,
    /// `m_isApproachPath`: the queued search is `findClosestPath`'s, to
    /// the cell nearest the destination.
    pub is_approach_path: bool,
    pub repulsors: [crate::object::ObjectId; 2],
    pub path_timestamp: u32,
    pub queue_for_path_frame: u32,
    /// `m_desiredSpeed` and `m_pathExtraDistance`.
    pub desired_speed: f32,
    pub path_extra_distance: f32,
    /// `m_lastCommandSource`.
    pub last_command_source: CommandSource,
    /// `m_crateCreated`: a crate this computer player's unit made by a kill
    /// (`CreateCrateDie`'s `notifyCrate`), until `checkForCrateToPickup`
    /// clears it.
    pub crate_created: crate::object::ObjectId,
    /// `m_path`, `m_retryPath` (whether the path is only the closest
    /// one) and `m_locomotorGoalType`.
    pub path: Option<Path>,
    pub retry_path: bool,
    pub locomotor_goal: LocomotorGoalType,
    /// `m_bumpSpeedLimit`: the speed a unit blocked on its path slows
    /// to, and picks up from.
    pub bump_speed_limit: f32,
    /// `m_ignoreObstacleID`: the object the unit paths and collides
    /// through, as it leaves it.
    pub ignore_obstacle: crate::object::ObjectId,
    /// `m_currentVictimID`.
    pub current_victim: crate::object::ObjectId,
    /// `DeployStyleAIUpdate`'s `m_state` and `m_frameToWaitForDeploy`.
    pub deploy_stage: DeployStage,
    pub deploy_frame: u32,
    /// `m_ignoreCollisionsUntil`: the frame until which its collisions
    /// leave it alone.
    pub ignore_collisions_until: u32,
    /// `m_canPathThroughUnits`.
    pub can_path_through_units: bool,
    /// `m_moveOutOfWay1` and `m_moveOutOfWay2`: the units it last moved
    /// out of the way of.
    pub move_out_of_way: [crate::object::ObjectId; 2],
    /// A dozer's primary machine, in its idle state (its tasks are not
    /// ported; it has none as a game starts).
    pub dozer: Option<DozerIdle>,
    /// `DeliverPayloadAIUpdate`'s own state, once delivering.
    pub deliver: Option<Box<crate::ai::deliver::Deliver>>,
    /// `DeliverPayloadAIUpdate::m_diveState`, a member of the update:
    /// `DIVESTATE_PREDIVE` as constructed, and reset by `deliverPayload`.
    pub deliver_dive_state: crate::ai::deliver::DiveState,
    /// `m_completedWaypoint`, an index into the map's waypoints.
    pub completed_waypoint: Option<usize>,
    /// A jet's own state.
    pub jet: Option<Jet>,
    /// A missile's own state.
    pub missile: Option<Box<crate::ai::missile::Missile>>,
    /// A railed transport's own state.
    pub railed: Option<RailedTransport>,
    /// A flight deck's own state.
    pub flight_deck: Option<FlightDeck>,
    /// The supply truck machine of a supply truck, Chinook or worker.
    pub supply_truck: Option<SupplyTruckState>,
    /// A supply truck's or worker's `m_forcePending`
    /// (`setForceWantingState`): set as a supply center puts it out.
    pub force_wanting: bool,
    /// `SupplyTruckAIUpdate`'s `m_preferredDock`.
    pub preferred_dock: crate::object::ObjectId,
    /// A supply truck's or worker's `m_numberBoxes`.
    pub number_boxes: i32,
    /// `WorkerStateMachine`'s state: `AS_SUPPLY_TRUCK` rather than the
    /// default `AS_DOZER`.
    pub worker_as_supply_truck: bool,
    /// `ChinookAIUpdate`'s `m_flightStatus`: flying (even on the ground)
    /// as made.
    pub chinook: Option<ChinookFlightStatus>,
    /// `ChinookAIUpdate`'s `m_pendingCommand`, while `m_hasPendingCommand`.
    pub chinook_pending: Option<(AiCommand, CommandSource)>,
    /// The `AICMD_GET_REPAIRED` arm of `ChinookAIUpdate`'s
    /// `m_pendingCommand`, while `m_hasPendingCommand`: its repair depot
    /// and source, kept while the Chinook takes off or finishes a landing
    /// or drop. (`AiCommand` has no repair variant yet.)
    pub chinook_pending_repair: Option<(crate::object::ObjectId, CommandSource)>,
    /// `ChinookAIUpdate`'s `m_airfieldForHealing`: the repair depot the
    /// Chinook registered with, or `INVALID_ID`.
    pub airfield_for_healing: crate::object::ObjectId,
    /// Whether the current move is `MOVE_TO_AND_LAND`, which becomes
    /// `LANDING` on arrival even after the airfield for healing is cleared.
    pub chinook_to_land: bool,
    /// `hasObjectsWantingToEnterOrExit`, of a Chinook's container, as of its
    /// last update.
    pub chinook_waiting: bool,
    /// `AssaultTransportAIUpdate`'s `m_newOccupantsAreNewMembers`, false
    /// as reset; it has no members, designated target or attack orders.
    pub assault_transport: Option<AssaultTransport>,
    /// `m_allowedToChase`, set on an assault transport's members.
    pub allowed_to_chase: bool,
    /// `HackInternetAIUpdate`'s `m_pendingCommand` and
    /// `m_hasPendingCommand`: a command that waits until the hacker has
    /// finished packing up.
    pub hack_pending: Option<(AiCommand, CommandSource)>,
}

/// `SupplyTruckStateMachine`'s current state: busy, its default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupplyTruckState {
    Busy,
    Idle,
    Wanting,
    Regrouping,
    Docking,
}

/// `AssaultTransportAIUpdate`'s state: its members, the target a
/// deploying shot designated, the attack orders it was given and
/// `m_newOccupantsAreNewMembers`. `reset` is the default. Its
/// `m_state` and `m_framesRemaining` are only ever reset.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AssaultTransport {
    pub members: Vec<AssaultMember>,
    /// `m_designatedTarget`.
    pub designated_target: crate::object::ObjectId,
    /// `m_isAttackMove` and `m_attackMoveGoalPos`.
    pub is_attack_move: bool,
    pub attack_move_goal: [f32; 3],
    /// `m_isAttackObject`.
    pub is_attack_object: bool,
    pub new_occupants_are_new_members: bool,
}

/// `m_memberIDs`, `m_memberHealing` and `m_newMember`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AssaultMember {
    pub id: crate::object::ObjectId,
    pub healing: bool,
    pub new_member: bool,
}

/// `ChinookFlightStatus`, of those ported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChinookFlightStatus {
    TakingOff,
    Flying,
    Landing,
    Landed,
    /// `CHINOOK_DOING_COMBAT_DROP`.
    DoingCombatDrop,
}

/// `ParkingPlaceBehavior`'s state.
#[derive(Debug, Clone, PartialEq)]
pub struct ParkingPlace {
    pub got_info: bool,
    pub spaces: Vec<ParkingSpace>,
    pub runways: Vec<ParkingRunway>,
    /// `m_healing`: those it heals, in the order they came.
    pub healing: Vec<crate::object::ObjectId>,
    pub next_heal_frame: u32,
}

/// `ParkingPlaceBehavior::ParkingPlaceInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct ParkingSpace {
    pub hangar_start: [f32; 3],
    pub hangar_start_orient: f32,
    pub location: [f32; 3],
    pub orientation: f32,
    pub prep: [f32; 3],
    pub runway: usize,
    pub door: usize,
    pub object_in_space: crate::object::ObjectId,
    pub reserved_for_exit: bool,
}

/// `ParkingPlaceBehavior::RunwayInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct ParkingRunway {
    pub start: [f32; 3],
    pub end: [f32; 3],
    pub in_use_by: crate::object::ObjectId,
    pub next_in_line_for_takeoff: crate::object::ObjectId,
    pub was_in_line: bool,
}

/// `JetAIUpdate`'s state, so far as ported.
#[derive(Debug, Clone, PartialEq)]
pub struct Jet {
    /// The `ALLOW_AIR_LOCO` and `HAS_PRODUCER_LOCATION` flags.
    pub allow_air_loco: bool,
    pub has_producer_location: bool,
    pub producer_location: [f32; 3],
    /// `m_returnToBaseFrame`, 0 for none.
    pub return_to_base_frame: u32,
    /// The `TAKEOFF_IN_PROGRESS`, `LANDING_IN_PROGRESS`,
    /// `TAXI_IN_PROGRESS`, `ALLOW_CIRCLING`, `USE_SPECIAL_RETURN_LOCO`,
    /// `HAS_PENDING_COMMAND` and
    /// `ALLOW_INTERRUPT_AND_RESUME_OF_CUR_STATE_FOR_RELOAD` flags.
    pub takeoff_in_progress: bool,
    pub landing_in_progress: bool,
    pub taxi_in_progress: bool,
    pub allow_circling: bool,
    pub use_special_return_loco: bool,
    pub has_pending_command: bool,
    pub allow_interrupt_for_reload: bool,
    /// A helicopter landed, whose `onExit` chooses its taxiing locomotors,
    /// which are drawn when its caller has the random numbers to hand.
    pub choose_taxi_set: bool,
    /// `m_mostRecentCommand`.
    pub most_recent_command: Option<(AiCommand, CommandSource)>,
    /// `m_attackLocoExpireFrame`, 0 for none.
    pub attack_loco_expire_frame: u32,
    /// `m_attackersMissExpireFrame`, 0 for none: until then the jet's
    /// attackers aim at its sneaky offset (`getSneakyTargetingOffset`).
    pub attackers_miss_expire_frame: u32,
    /// The data's `SneakyOffsetWhenAttacking`.
    pub sneaky_offset_when_attacking: f32,
    /// The data's locomotor sets that `chooseLocomotorSet` asks for.
    pub attacking_locomotor: usize,
    pub returning_locomotor: usize,
    /// `m_landingPosForHelipadStuff`.
    pub landing_pos_for_helipad: [f32; 3],
}

impl Jet {
    /// `JetAIUpdate::friend_getPendingCommandType`: the command most
    /// recently given while `HAS_PENDING_COMMAND` is set, or none for
    /// `AICMD_NO_COMMAND`. The stored `m_mostRecentCommand` is always
    /// updated, pending or not, so the flag gates it exactly as the
    /// original does.
    pub fn pending_command(&self) -> Option<&AiCommand> {
        if self.has_pending_command {
            self.most_recent_command
                .as_ref()
                .map(|(command, _source)| command)
        } else {
            None
        }
    }

    /// `JetAIUpdate::friend_purgePendingCommand`.
    pub fn purge_pending_command(&mut self) {
        self.has_pending_command = false;
    }
}

/// `AICommandParms`, of the commands a jet may have to keep for later.
#[derive(Debug, Clone, PartialEq)]
pub enum AiCommand {
    Idle,
    /// `AICMD_HACK_INTERNET`: a hacker enters its machine.
    HackInternet,
    GuardTunnelNetwork(GuardMode),
    MoveTo([f32; 3]),
    MoveToObject(crate::object::ObjectId),
    FollowPath {
        path: Vec<[f32; 3]>,
        ignore: crate::object::ObjectId,
        exit_production: bool,
    },
    /// `AICMD_FOLLOW_PATH_APPEND`: the waypoint, joined to the unit's
    /// movement only when the command runs (`privateFollowPathAppend`).
    FollowPathAppend([f32; 3]),
    FollowWaypointPath(usize),
    AttackMove([f32; 3]),
    Hunt,
    AttackArea(usize),
    Enter(crate::object::ObjectId),
    /// `AICMD_EXIT`, with the object to leave (`parms->m_obj`, `None` for
    /// the rider's own container).
    Exit {
        target: Option<crate::object::ObjectId>,
    },
    /// `AICMD_ATTACK_POSITION` and its shot limit.
    AttackPosition {
        pos: [f32; 3],
        max_shots: i32,
    },
    Wander {
        waypoint: usize,
        panic: bool,
    },
    WanderInPlace,
    FollowWaypointPathExact {
        waypoint: usize,
        as_team: bool,
    },
    FollowWaypointPathAsTeam(usize),
    /// `AICMD_ATTACK_OBJECT`, or `AICMD_FORCE_ATTACK_OBJECT` when
    /// `force` is set.
    AttackObject {
        victim: crate::object::ObjectId,
        max_shots: Option<i32>,
        force: bool,
    },
    MoveAwayFromUnit(crate::object::ObjectId),
    Guard(GuardTarget, GuardMode),
    /// `AICMD_GUARD_RETALIATE`: the aggressor and the position to guard.
    GuardRetaliate {
        victim: crate::object::ObjectId,
        position: [f32; 3],
    },
    /// `AICMD_ATTACK_TEAM`, an index among the teams.
    AttackTeam {
        team: usize,
        max_shots: i32,
    },
    /// `AICMD_COMBATDROP`.
    CombatDrop {
        target: crate::object::ObjectId,
        pos: [f32; 3],
    },
    /// `AICMD_ATTACKFOLLOW_WAYPOINT_PATH` and `_AS_TEAM`.
    AttackFollowWaypointPath {
        waypoint: usize,
        as_team: bool,
        /// `m_intValue`, the shot limit.
        max_shots: i32,
    },
    /// `AICMD_FACE_OBJECT`: the target's ID, as `AICommandParmsStorage`
    /// keeps it; a target that is gone when the command is reconstituted
    /// faces nothing.
    FaceObject(crate::object::ObjectId),
    /// `AICMD_FACE_POSITION`.
    FacePosition([f32; 3]),
    /// `AICMD_GET_REPAIRED`: the repair depot.
    GetRepaired(crate::object::ObjectId),
    /// `AICMD_GET_HEALED`: the heal pad.
    GetHealed(crate::object::ObjectId),
    /// `AICMD_EVACUATE`, as `AIGroup::groupEvacuate`'s `aiEvacuate(FALSE,
    /// cmdSource)` sends it (stealthed riders stay undetected).
    Evacuate,
    /// `AICMD_DOCK`: the dock.
    Dock(crate::object::ObjectId),
}

/// `GuardTargetType` with what is guarded: a position, an object or a trigger
/// area of the map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GuardTarget {
    Position([f32; 3]),
    Object(crate::object::ObjectId),
    Area(usize),
}

/// `GuardTargetType` itself (`AIUpdate.h:89-95`), in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardTargetType {
    Location,
    Object,
    Area,
    None,
}

impl GuardTargetType {
    /// The enum's value in a save.
    pub fn value(self) -> u32 {
        self as u32
    }

    /// The type a saved value names; anything past the last is `None`.
    pub fn from_value(value: u32) -> Self {
        match value {
            0 => Self::Location,
            1 => Self::Object,
            2 => Self::Area,
            _ => Self::None,
        }
    }
}

/// `GuardMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardMode {
    Normal,
    WithoutPursuit,
    FlyingUnitsOnly,
}

/// The states of `AIGuardMachine`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardStage {
    Inner,
    Return,
    Idle,
    Outer,
    GetCrate,
    AttackAggressor,
}

/// `ExitConditions`: a guard's attack always ends when no goal is left or it
/// has gone too far; `expires` adds `m_attackGiveUpFrame`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GuardExit {
    pub center: [f32; 3],
    pub radius_sqr: f32,
    pub give_up_frame: u32,
    pub expires: bool,
}

/// `AIGuardState` and its `AIGuardMachine`.
#[derive(Debug, Clone, PartialEq)]
pub struct GuardState {
    pub target_to_guard: crate::object::ObjectId,
    pub area: Option<usize>,
    pub position: [f32; 3],
    /// `m_nemesisToAttack`.
    pub nemesis: crate::object::ObjectId,
    pub mode: GuardMode,
    pub stage: GuardStage,
    /// `m_nextReturnScanTime` or `m_nextEnemyScanTime`.
    pub next_scan_time: u32,
    pub guardee_pos: [f32; 3],
    /// `AIGuardReturnState`'s move.
    pub move_to: MoveToState,
    /// The attack of the states that have one.
    pub attack: Option<Box<AttackState>>,
    pub exit: GuardExit,
    /// `AI_GUARD_TUNNEL_NETWORK`, with its `AITNGuardMachine`.
    pub tunnel_network: bool,
    /// The tunnel its `AITNGuardReturnState` goes into.
    pub enter_goal: crate::object::ObjectId,
    /// Whether this is an `AIGuardRetaliateMachine` (`AI_GUARD_RETALIATE`)
    /// rather than an `AIGuardMachine`: the two machines share this state.
    pub retaliate: bool,
}

/// `TaxiType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaxiMode {
    FromHangar,
    FromParking,
    ToParking,
}

/// `JetOrHeliTaxiState`, an `AIMoveOutOfTheWayState`.
#[derive(Debug, Clone, PartialEq)]
pub struct TaxiState {
    pub move_to: MoveToState,
    pub mode: TaxiMode,
}

/// `JetTakeoffOrLandingState`, an `AIFollowPathState`, with its `m_maxLift`.
#[derive(Debug, Clone, PartialEq)]
pub struct JetFlightState {
    pub follow: FollowPathState,
    pub landing: bool,
    pub max_lift: f32,
    /// `m_landingSoundPlayed`: the wheels have screeched (client only).
    pub landing_sound_played: crate::sx::Unsaved<bool>,
}

/// `HeliTakeoffOrLandingState`.
#[derive(Debug, Clone, PartialEq)]
pub struct HeliFlightState {
    pub path: [[f32; 3]; 2],
    pub index: usize,
    pub landing: bool,
}

/// `JetPauseBeforeTakeoffState`, an `AIFaceState`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PauseBeforeTakeoffState {
    pub when_takeoff: u32,
    pub when_transfer: u32,
    pub waited_for_taxi: crate::object::ObjectId,
    pub reset_timer: bool,
    pub can_turn_in_place: bool,
}

/// `AIStateMachine`, as `initDefaultState` leaves it: in `AI_IDLE`, the
/// first state it defines, which every derived machine keeps, until a
/// move puts it in `AI_MOVE_TO`.
#[derive(Debug, Clone, PartialEq)]
pub struct AiMachine {
    /// `AIIdleState`'s `m_initialSleepOffset` and `m_inited`.
    pub idle_initial_sleep_offset: u16,
    pub idle_inited: bool,
    /// `AIInternalMoveToState::m_adjustDestinations` of the machine's
    /// `AI_FOLLOW_PATH` and `AI_FOLLOW_EXITPRODUCTION_PATH` objects (two
    /// `AIFollowPathState`s), indexed by whether it is the exit production
    /// path. Retail makes each state once and reuses it, so entering a new
    /// follow path inherits whether the previous one could still adjust its
    /// destination. `AIInternalMoveToState`'s constructor starts it true.
    pub follow_path_adjusts: [bool; 2],
    /// The machine's one `AIAttackMoveToState` object keeps
    /// `m_pathGoalPosition`, `m_blockedRepathTimestamp` and
    /// `m_pathTimestamp` from its last use, whatever states ran since: the
    /// values as it was last updated or left, or `None` before its first
    /// use (the constructor's zeros).
    pub attack_move_instance: Option<([f32; 3], u32, u32)>,
    /// `AIFollowPathState::m_retryCount` of the machine's `AI_FOLLOW_PATH`
    /// and `AI_FOLLOW_EXITPRODUCTION_PATH` objects. The constructor sets 10
    /// and `onEnter` never resets it, so a machine has ten failed points in
    /// all, not ten per path.
    pub follow_path_retry_count: [i32; 2],
    /// `AI_ATTACK_MOVE_TO`'s `AIAttackMoveStateMachine` idle state's
    /// `m_initialSleepOffset`, drawn when `AIStateMachine`'s constructor
    /// defines that state. Retail reads it through the sub-machine's
    /// `AIIdleState::doInitIdleState`/update sleep; the port does not model
    /// that sub-machine's idle updates yet.
    pub attack_move_idle_sleep_offset: u16,
    /// `AI_ATTACKFOLLOW_WAYPOINT_PATH_AS_TEAM`'s
    /// `AIAttackMoveStateMachine` idle state's `m_initialSleepOffset`.
    pub attack_follow_team_idle_sleep_offset: u16,
    /// `AI_ATTACKFOLLOW_WAYPOINT_PATH_AS_INDIVIDUALS`'s
    /// `AIAttackMoveStateMachine` idle state's `m_initialSleepOffset`.
    pub attack_follow_individuals_idle_sleep_offset: u16,
    /// `StateMachine::m_sleepTill`, 0 when awake.
    pub sleep_till: u32,
    /// The current state.
    pub state: AiStateId,
    /// `StateMachine::m_goalPosition`.
    pub goal_position: [f32; 3],
    /// `StateMachine::m_goalObjectID`.
    pub goal_object: crate::object::ObjectId,
    /// `AIStateMachine::m_goalPath`, the points a unit follows.
    pub goal_path: Vec<[f32; 3]>,
    /// `m_temporaryState`, `AI_MOVE_OUT_OF_THE_WAY` or `AI_MOVE_TO`, and
    /// `m_temporaryStateFramEnd`.
    pub temporary: Option<TemporaryState>,
}

/// Which `AIAttackMoveStateMachine` an attack state owns, whose idle
/// state's `AIIdleState::onEnter` resets the mood check and draws its
/// `m_initialSleepOffset`: `AI_ATTACK_MOVE_TO`'s machine, or the one of
/// `AI_ATTACKFOLLOW_WAYPOINT_PATH_AS_TEAM` or
/// `AI_ATTACKFOLLOW_WAYPOINT_PATH_AS_INDIVIDUALS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AttackIdleMachine {
    AttackMove,
    FollowTeam,
    FollowIndividuals,
}

/// `AIMoveOutOfTheWayState`, an `AIInternalMoveToState` in the machine's
/// temporary state, which updates in place of the current state until it
/// ends, or until the frame it runs out of time.
#[derive(Debug, Clone, PartialEq)]
pub struct TemporaryState {
    pub move_to: MoveToState,
    pub frame_end: u32,
    /// Whether it is `AI_MOVE_TO`, the very state a machine moving already
    /// is in, rather than `AI_MOVE_OUT_OF_THE_WAY`.
    pub is_move_to: bool,
    /// Whether it is `AI_BUSY`, which only holds the machine.
    pub busy: bool,
    /// Whether it is updating now. An `AI_MOVE_OUT_OF_THE_WAY` is its own
    /// state, so what the current state does meanwhile (entering after a
    /// clear) is the current state's.
    pub running: bool,
    /// `AI_FOLLOW_EXITPRODUCTION_PATH`, which `doQuickExit` sets for a unit
    /// leaving a tunnel in a hurry: the machine's one exit-production
    /// `AIFollowPathState`, whose move is its own (`move_to` is unused).
    pub follow: Option<FollowPathState>,
}

/// `DeployStateTypes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeployStage {
    #[default]
    ReadyToMove,
    Deploy,
    ReadyToAttack,
    Undeploy,
    AligningTurrets,
}

/// The AI states ported.
#[derive(Debug, Clone, PartialEq)]
pub enum AiStateId {
    Idle,
    /// No current state (`m_currentState == NULL`): what
    /// `StateMachine::clear` leaves when nothing sets a state after it, as
    /// in `AIUpdateInterface::joinTeam` with no other team member
    /// (`ea-AIUpdate.cpp:2550-2576`). `getCurrentStateID()` is then
    /// `INVALID_STATE_ID`, but `isInIdleState()` holds ("stateless things
    /// are considered 'idle'", `ea-StateMachine.h:267`), and
    /// `updateStateMachine` fails at once (`ea-StateMachine.cpp:422-474`),
    /// so the AI never sleeps.
    Stateless,
    /// `AI_BUSY`, `AIBusyState`: nothing, until told otherwise.
    Busy,
    /// `UNPACKING`, `UnpackingState`: a hacker setting up, its frames left.
    HackInternetUnpacking {
        frames_remaining: u32,
    },
    /// `HACK_INTERNET`, `HackInternetState`: the cash cycle, its frames
    /// until the next payout.
    HackInternet {
        frames_remaining: u32,
    },
    /// `PACKING`, `PackingState`: a hacker putting its gear away, its
    /// frames left before the pending command runs.
    HackInternetPacking {
        frames_remaining: u32,
    },
    /// `MOVE_TO_COMBAT_DROP`, `ChinookMoveToBldgState`.
    ChinookMoveToBuilding(Box<crate::ai::combat_drop::MoveToBuildingState>),
    /// `DO_COMBAT_DROP`, `ChinookCombatDropState`: its ropes.
    ChinookCombatDrop(Vec<crate::ai::combat_drop::Rope>),
    /// `AI_RAPPEL_INTO`, `AIRappelState`.
    Rappel(crate::ai::combat_drop::RappelState),
    /// `AI_FACE_OBJECT` or `AI_FACE_POSITION`, `AIFaceState`.
    Face {
        object: bool,
        can_turn_in_place: bool,
    },
    /// `ChinookTakeoffOrLandingState`.
    ChinookFlight {
        dest: [f32; 3],
        landing: bool,
    },
    /// `AI_EXIT`, `AIExitState`: waiting to leave the goal.
    Exit {
        goal: crate::object::ObjectId,
    },
    MoveTo(MoveToState),
    /// `RETURNING_FOR_LANDING`, `JetOrHeliReturnForLandingState`.
    ReturningForLanding(MoveToState),
    /// `RETURN_TO_DEAD_AIRFIELD`, `JetOrHeliReturningToDeadAirfieldState`.
    ReturnToDeadAirfield(MoveToState),
    /// `CIRCLING_DEAD_AIRFIELD`, `JetOrHeliCirclingDeadAirfieldState`.
    CirclingDeadAirfield {
        check_airfield: i32,
    },
    /// `TAKING_OFF_AWAIT_CLEARANCE` and `LANDING_AWAIT_CLEARANCE`,
    /// `JetAwaitingRunwayState`.
    AwaitingRunway {
        landing: bool,
    },
    /// `TAKING_OFF` and `LANDING` of a jet.
    JetFlight(Box<JetFlightState>),
    /// `TAKING_OFF` and `LANDING` of a helicopter.
    HeliFlight(Box<HeliFlightState>),
    /// `TAXI_TO_TAKEOFF`, `TAXI_FROM_LANDING` and `TAXI_FROM_HANGAR`.
    Taxi(TaxiState),
    /// `PAUSE_BEFORE_TAKEOFF`.
    PauseBeforeTakeoff(PauseBeforeTakeoffState),
    /// `ORIENT_FOR_PARKING_PLACE`, `JetOrHeliParkOrientState`.
    ParkOrient,
    /// `RELOAD_AMMO`, `JetOrHeliReloadAmmoState`.
    ReloadAmmo {
        reload_time: u32,
        reload_done_frame: u32,
    },
    FollowPath(FollowPathState),
    FollowWaypointPath(FollowWaypointPathState),
    /// `AI_ATTACK_MOVE_TO`.
    AttackMoveTo(AttackMoveToState),
    /// `AI_ATTACK_OBJECT`.
    Attack(Box<AttackState>),
    /// `AI_HUNT`, `AI_ATTACK_AREA` and `AI_ATTACK_SQUAD`.
    Hunt(Box<HuntState>),
    /// `AI_GUARD`.
    Guard(Box<GuardState>),
    /// `AI_MOVE_AND_EVACUATE` and `AI_MOVE_AND_EVACUATE_AND_EXIT`.
    MoveAndEvacuate(Box<MoveAndEvacuateState>),
    /// `AI_MOVE_AND_DELETE`.
    MoveAndDelete(Box<MoveAndDeleteState>),
    /// `AI_WANDER` and `AI_PANIC`.
    Wander(Box<WanderState>),
    /// `AI_WANDER_IN_PLACE`.
    WanderInPlace(Box<WanderInPlaceState>),
    MoveAwayFromRepulsors(Box<MoveAwayFromRepulsorsState>),
    /// `AI_MOVE_AND_TIGHTEN`.
    MoveAndTighten(Box<MoveAndTightenState>),
    /// `AI_FOLLOW_WAYPOINT_PATH_AS_INDIVIDUALS_EXACT` and `_AS_TEAM_EXACT`.
    FollowWaypointExact(Box<FollowExactState>),
    /// `AI_ENTER`.
    Enter(EnterState),
    /// `AI_DOCK`.
    Dock(Box<DockState>),
    /// `AI_DEAD`.
    Dead,
}

/// `AIAttackState` with its `AttackStateMachine`: the state it is in, the
/// machine's goal object, the victim's team and first position, and
/// `AIAttackAimAtTargetState`'s parts.
#[derive(Debug, Clone, PartialEq)]
pub struct AttackState {
    pub stage: AttackStage,
    pub goal: crate::object::ObjectId,
    pub victim_team: Option<usize>,
    pub original_victim_pos: [f32; 3],
    pub can_turn_in_place: bool,
    pub set_locomotor: bool,
    /// The internal moves of `AIAttackPursueTargetState` and
    /// `AIAttackApproachTargetState`, and their `m_isInitialApproach`.
    pub pursue_move: MoveToState,
    pub approach_move: MoveToState,
    pub initial_pursue: bool,
    pub initial_approach: bool,
    /// Their `m_prevVictimPos`, `m_approachTimestamp` and `m_stopIfInRange`.
    pub prev_victim_pos: [f32; 3],
    pub approach_timestamp: u32,
    pub stop_if_in_range: bool,
    /// `m_lockedWeaponOnEnter`: the slot of the weapon locked on entering.
    pub locked_weapon_on_enter: Option<usize>,
    /// `m_follow`: an `AIGuardAttackAggressorState` or
    /// `AITNGuardAttackAggressorState` attack keeps approaching a mobile
    /// victim (`AIGuard.cpp:840`, `AITNGuard.cpp:813`).
    pub follow: bool,
    /// The goal of the machine running a nested `AIAttackState` (an attack
    /// move's, hunt's or guard's sub-machine), kept apart from [`Self::goal`]
    /// (`m_attackMachine`'s) only while they differ: the fire state's patch
    /// 1.01 retarget (`AIStates.cpp:5289-5299`) points the attack machine at
    /// a transferred victim, but `transferAttack` sets only the AI's own
    /// machine goal, so the owning sub-machine still names the old victim
    /// and `AIAttackState::update` ends the attack once that one is gone.
    pub owner_goal: Option<crate::object::ObjectId>,
}

/// `AIMoveAndEvacuateState`.
#[derive(Debug, Clone, PartialEq)]
pub struct MoveAndEvacuateState {
    pub move_to: MoveToState,
    pub origin: [f32; 3],
    /// `AI_MOVE_AND_EVACUATE_AND_EXIT`: it goes on to `AI_MOVE_AND_DELETE`.
    pub and_exit: bool,
}

/// `AIMoveAndDeleteState`.
#[derive(Debug, Clone, PartialEq)]
pub struct MoveAndDeleteState {
    pub move_to: MoveToState,
    pub append_goal_position: bool,
}

/// `AIWanderState` or `AIPanicState`.
#[derive(Debug, Clone, PartialEq)]
pub struct WanderState {
    pub move_to: MoveToState,
    pub current_waypoint: usize,
    pub prior_waypoint: Option<usize>,
    pub group_offset: [f32; 2],
    pub timer: i32,
    pub wait_frames: i32,
    pub panic: bool,
}

/// `AIWanderInPlaceState`.
#[derive(Debug, Clone, PartialEq)]
pub struct WanderInPlaceState {
    pub move_to: MoveToState,
    pub origin: [f32; 3],
    pub timer: i32,
    pub wait_frames: i32,
}

/// `AIMoveAwayFromRepulsorsState`.
#[derive(Debug, Clone, PartialEq)]
pub struct MoveAwayFromRepulsorsState {
    pub move_to: MoveToState,
    pub ok_to_repath_times: i32,
    pub check_for_path: bool,
}

/// `AIMoveAndTightenState`: one repath allowed if stuck, and whether it
/// still waits for its approach path before adjusting its destination.
#[derive(Debug, Clone, PartialEq)]
pub struct MoveAndTightenState {
    pub move_to: MoveToState,
    pub ok_to_repath_times: i32,
    pub check_for_path: bool,
}

/// `AIFollowWaypointPathExactState`.
#[derive(Debug, Clone, PartialEq)]
pub struct FollowExactState {
    pub move_to: MoveToState,
    pub last_waypoint: usize,
}

/// `AIHuntState` or `AIAttackAreaState`: `m_nextEnemyScanTime`, and the
/// goal of its `AIAttackThenIdleStateMachine`, which unless idle is in its
/// `AI_ATTACK_OBJECT` state.
#[derive(Debug, Clone, PartialEq)]
pub struct HuntState {
    pub is_area: bool,
    /// With `AI_ATTACK_SQUAD`, the machine's `m_goalSquad`: the victim team's
    /// members when the order came.
    pub squad: Option<Vec<crate::object::ObjectId>>,
    pub next_enemy_scan_time: u32,
    pub goal: crate::object::ObjectId,
    pub attack: Option<Box<AttackState>>,
    /// The machine's `AIIdleState::m_inited`: set when it goes idle, and
    /// cleared by the idle state's first update (`doInitIdleState`).
    pub idle_inited: bool,
}

/// The states of `AttackStateMachine`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttackStage {
    Aim,
    Fire,
    Pursue,
    Approach,
}

/// `AIDockState` with its `AIDockMachine`: the state it is in and the
/// machine's goal object and `m_approachPosition`, with the parts of its
/// states: the current move, `AIDockWaitForClearanceState`'s `m_enterFrame`
/// and `AIDockProcessDockState`'s `m_nextDockActionFrame`.
#[derive(Debug, Clone, PartialEq)]
pub struct DockState {
    pub stage: DockStage,
    pub goal: crate::object::ObjectId,
    pub approach_position: i32,
    pub move_to: MoveToState,
    pub enter_frame: u32,
    pub next_dock_action_frame: u32,
    /// `AIDockProcessDockState::m_droneID`.
    pub drone: crate::object::ObjectId,
}

/// The states of `AIDockMachine`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockStage {
    Approach,
    WaitForClearance,
    AdvancePosition,
    MoveToEntry,
    MoveToDock,
    ProcessDock,
    MoveToExit,
    MoveToRally,
}

/// `AIEnterState`, an `AIInternalMoveToState`, with the machine's goal
/// object it heads for. Only a Chinook looks at a container's wanters, so
/// `m_entryToClear` is not kept.
#[derive(Debug, Clone, PartialEq)]
pub struct EnterState {
    pub move_to: MoveToState,
    pub goal: crate::object::ObjectId,
}

/// `AIAttackMoveToState`, an `AIMoveToState`: the source of the command
/// it restores after an attack, the retries of a move ending short, and
/// the frame it may move again after one. Its attack machine stays idle
/// until a unit attacks, which is not ported.
#[derive(Debug, Clone, PartialEq)]
pub struct AttackMoveToState {
    pub move_to: MoveToState,
    pub command_source: CommandSource,
    pub retry_count: i32,
    pub frame_to_sleep_until: u32,
    /// `m_attackMoveMachine`, unless idle, in its `AI_ATTACK_OBJECT` state.
    pub attack: Option<Box<AttackState>>,
}

/// `AIFollowWaypointPathState`, an `AIInternalMoveToState`, for
/// `AI_FOLLOW_WAYPOINT_PATH_AS_INDIVIDUALS`: the waypoint it heads for
/// and the one before (indexes into the terrain's waypoints), and its
/// frames asleep. Moving as individuals, it has no group offset.
#[derive(Debug, Clone, PartialEq)]
pub struct FollowWaypointPathState {
    pub move_to: MoveToState,
    pub current_waypoint: Option<usize>,
    pub prior_waypoint: Option<usize>,
    pub frames_sleeping: i32,
    /// `m_moveAsGroup`, `m_groupOffset` and `m_appendGoalPosition`.
    pub as_group: bool,
    pub group_offset: [f32; 2],
    pub append_goal_position: bool,
    /// `AIAttackFollowWaypointPathState`: whether it is one.
    pub attack_follow: bool,
    /// And its `m_attackFollowMachine` when attacking.
    pub attack: Option<Box<AttackState>>,
}

/// A `FlightDeckBehavior`'s space: where its jet parks (the bone's
/// position and angle), its runway, and the jet in it.
#[derive(Debug, Clone, PartialEq)]
pub struct FlightDeckSpace {
    pub prep: [f32; 3],
    pub orientation: f32,
    pub runway: usize,
    pub object_in_space: crate::object::ObjectId,
}

/// `FlightDeckBehavior`'s `RunwayInfo`, from its bones: its takeoff and
/// landing strips, the points it taxis over, the points from a creation on
/// (the first where a replacement appears) and the way that one faces,
/// and who holds it for takeoff or landing.
#[derive(Debug, Clone, PartialEq)]
pub struct FlightDeckRunway {
    pub start: [f32; 3],
    pub end: [f32; 3],
    pub landing_start: [f32; 3],
    pub landing_end: [f32; 3],
    pub taxi: Vec<[f32; 3]>,
    pub creation: Vec<[f32; 3]>,
    pub start_orient: f32,
    /// `m_inUseByForTakeoff` and `m_inUseByForLanding`. Nothing reserves a
    /// flight deck's runway yet, so they stay `INVALID_ID`; a jet that is
    /// reserved for takeoff may not give up its space.
    pub in_use_by_for_takeoff: crate::object::ObjectId,
    pub in_use_by_for_landing: crate::object::ObjectId,
}

/// `FlightDeckBehavior`'s own state: whether its spaces are built and
/// its payload's template found, the spaces, and its cleanup and
/// production frames, and who it heals. Its launch timers are not kept:
/// nothing orders a launch yet.
#[derive(Debug, Clone, PartialEq)]
pub struct FlightDeck {
    pub got_info: bool,
    pub has_payload: bool,
    pub spaces: Vec<FlightDeckSpace>,
    pub runways: Vec<FlightDeckRunway>,
    pub next_cleanup_frame: u32,
    pub started_production_frame: u32,
    pub next_allowed_production_frame: u32,
    /// `m_healing`, those parked and allowed no air locomotors, and
    /// `m_nextHealFrame`.
    pub healing: Vec<crate::object::ObjectId>,
    pub next_heal_frame: u32,
    /// `m_designatedCommand`: the deck's own order, `None` for
    /// `AICMD_NO_COMMAND`. Its target and position are kept apart, as
    /// retail keeps them.
    pub designated_command: Option<AiCommand>,
    /// `m_designatedTarget`.
    pub designated_target: crate::object::ObjectId,
    /// `m_designatedPosition`.
    pub designated_position: [f32; 3],
    /// Per runway: `m_nextLaunchWaveFrame`, `m_rampUpFrame`,
    /// `m_catapultSystemFrame`, `m_lowerRampFrame` and `m_rampUp`.
    pub next_launch_wave_frame: [u32; 2],
    pub ramp_up_frame: [u32; 2],
    pub catapult_system_frame: [u32; 2],
    pub lower_ramp_frame: [u32; 2],
    pub ramp_up: [bool; 2],
}

/// `RailedTransportAIUpdate`'s own state: its waypoint paths (start and
/// end waypoint IDs, 0 for none, in `MAX_WAYPOINT_PATHS` slots), how many
/// were found, the current one (-1 for none) and whether it is in
/// transit. The dock it opens and closes is not kept (only docking, which
/// nothing does yet, reads it).
#[derive(Debug, Clone, PartialEq)]
pub struct RailedTransport {
    pub in_transit: bool,
    pub paths: [(u32, u32); 32],
    pub num_paths: i32,
    pub current_path: i32,
    pub waypoint_data_loaded: bool,
}

/// `AIFollowPathState`, an `AIInternalMoveToState`, for `AI_FOLLOW_PATH`
/// or `AI_FOLLOW_EXITPRODUCTION_PATH`: the point of the goal path it
/// heads for, whether it may adjust the last, and its retries.
#[derive(Debug, Clone, PartialEq)]
pub struct FollowPathState {
    pub move_to: MoveToState,
    pub exit_production: bool,
    pub index: i32,
    pub adjust_final: bool,
    pub retry_count: i32,
}

/// `AIMoveToState`, an `AIInternalMoveToState`: where it goes, whether
/// it may adjust that, whether it waits for its path, its one more
/// repath, and when it last asked for a path.
#[derive(Debug, Clone, PartialEq)]
pub struct MoveToState {
    pub goal_position: [f32; 3],
    /// `m_pathGoalPosition`, the goal its path was found for.
    pub path_goal_position: [f32; 3],
    /// `m_blockedRepathTimestamp`: when it last found itself blocked.
    pub blocked_repath_timestamp: u32,
    pub adjusts_destination: bool,
    pub waiting_for_path: bool,
    pub try_one_more_repath: bool,
    pub path_timestamp: u32,
}

/// `LocomotorGoalType`, of those ported.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LocomotorGoalType {
    None,
    PositionOnPath,
    /// `POSITION_EXPLICIT`, with `m_locomotorGoalData`.
    PositionExplicit([f32; 3]),
    /// `ANGLE`, with `m_locomotorGoalData.x`.
    Angle(f32),
}

/// `CommandSourceType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandSource {
    Player,
    Script,
    Ai,
    /// `CMD_FROM_DOZER`: a bored dozer clearing mines.
    Dozer,
}

/// `TurretAI`, as its constructor leaves it: in its idle state.
#[derive(Debug, Clone, PartialEq)]
pub struct Turret {
    pub enabled: bool,
    pub fires_while_turning: bool,
    pub angle: f32,
    pub pitch: f32,
    /// The idle state's `m_nextIdleScan`.
    pub next_idle_scan: u32,
    /// `m_sleepUntil`, 0 at first.
    pub sleep_until: u32,
    /// The turret state machine's `m_sleepTill`.
    pub machine_sleep_till: u32,
    /// The turret state machine's current state.
    pub state: TurretState,
    /// The idle scan state's `m_desiredAngle`, from the natural angle.
    pub desired_angle: f32,
    /// The hold state's `m_timestamp`: when to recenter.
    pub hold_until: u32,
    /// `m_target != TARGET_NONE`: the turret has an object (`target`) or a
    /// position (`target_is_position`) target.
    pub has_target: bool,
    /// `m_target == TARGET_POSITION`; otherwise a target is an object.
    pub target_is_position: bool,
    pub target: crate::object::ObjectId,
    /// `m_targetWasSetByIdleMood`.
    pub target_was_set_by_idle_mood: bool,
    /// `m_isForceAttacking`: the last object target was given by a forced
    /// attack, so the aim state checks it as a forced, continued target.
    pub force_attacking: bool,
    /// `m_victimInitialTeam`.
    pub victim_team: Option<usize>,
    /// `m_positiveSweep`.
    pub positive_sweep: bool,
    /// `m_enableSweepUntil`.
    pub enable_sweep_until: u32,
    /// `m_continuousFireExpirationFrame`: -1 (never) until the first shot,
    /// then `now + 3` with each; the turning sound holds while it is ahead.
    pub continuous_fire_expiration: u32,
    /// `m_didFire`.
    pub did_fire: bool,
}

/// The turret states an idle turret goes through: idle, scanning to an
/// angle, holding it, and recentering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurretState {
    Idle,
    IdleScan,
    Aim,
    Fire,
    Hold,
    Recenter,
}

/// `LOCOMOTORSET_NORMAL`, `LOCOMOTORSET_NORMAL_UPGRADED` and
/// `LOCOMOTORSET_TAXIING`.
pub(crate) const LOCOMOTORSET_NORMAL: usize = 0;
const LOCOMOTORSET_NORMAL_UPGRADED: usize = 1;
pub(crate) const LOCOMOTORSET_WANDER: usize = 3;
pub(crate) const LOCOMOTORSET_PANIC: usize = 4;
pub(crate) const LOCOMOTORSET_SUPERSONIC: usize = 6;
pub(crate) const LOCOMOTORSET_TAXIING: usize = 5;

/// `IDLE_COUNTDOWN_DELAY`: two seconds.
pub const IDLE_COUNTDOWN_DELAY: i32 = 60;

impl Turret {
    /// `TurretAI::TurretAI`: its state machine starts idle, and entering
    /// the idle state picks when to scan next. The object's AI module is
    /// not set while it is being made, so the mood check is not reset and
    /// the idle state does not sleep. A turret controlling no weapon slot
    /// is invalid data.
    fn new(data: &TurretAiData, now: u32, random: &mut Random) -> io::Result<Self> {
        if data.weapon_slots == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "a turret controlling no weapon slot",
            ));
        }
        let (min, max) = (data.min_idle_scan_interval, data.max_idle_scan_interval);
        let delay = random.inclusive_i32(min as i32, max as i32) as u32;
        Ok(Self {
            enabled: !data.initially_disabled,
            fires_while_turning: data.fires_while_turning,
            angle: data.natural_turret_angle,
            pitch: data.natural_turret_pitch,
            next_idle_scan: now.wrapping_add(delay),
            sleep_until: 0,
            machine_sleep_till: 0,
            state: TurretState::Idle,
            desired_angle: 0.0,
            hold_until: 0,
            has_target: false,
            target_is_position: false,
            target: crate::object::INVALID_ID,
            target_was_set_by_idle_mood: false,
            force_attacking: false,
            victim_team: None,
            positive_sweep: true,
            enable_sweep_until: 0,
            continuous_fire_expiration: u32::MAX,
            did_fire: false,
        })
    }
}

impl AiState {
    /// `AIUpdateInterface::AIUpdateInterface`: the turrets, then the
    /// normal locomotor set (`chooseLocomotorSet`). A set named with only
    /// `None` is chosen though empty. The current locomotor is chosen
    /// from the pathfinder's cell at the origin, where the object still
    /// is.
    fn new(
        data: &AiUpdateModuleData,
        refs: &BehaviorRefs<'_>,
        now: u32,
        random: &mut Random,
    ) -> io::Result<Self> {
        let mut turrets = [None, None];
        for (slot, turret) in data.turrets.iter().enumerate() {
            if let Some(turret) = turret {
                turrets[slot] = Some(Turret::new(turret, now, random)?);
            }
        }
        let mut state = Self {
            turrets,
            locomotor_set: LocomotorSet::default(),
            current_locomotor_set: None,
            machine: None,
            next_mood_check_time: 0,
            randomly_offset_mood_check: false,
            attitude: 0,
            is_recruitable: true,
            upgraded_locomotors: false,
            current_locomotor: None,
            attack_info: None,
            area_to_guard: None,
            guard_target_types: [GuardTargetType::None; 2],
            location_to_guard: [0.0; 3],
            object_to_guard: crate::object::INVALID_ID,
            current_locomotor_known: true,
            pathfind_goal_cell: [-1, -1],
            pathfind_cur_cell: [-1, -1],
            destination_layer: None,
            is_blocked: false,
            blocked_frames: 0,
            cur_max_blocked_speed: 0.0,
            is_blocked_and_stuck: false,
            is_ai_dead: false,
            is_moving: false,
            movement_complete: false,
            waiting_for_path: false,
            requested_destination: [0.0; 3],
            is_final_goal: false,
            is_attack_path: false,
            requested_victim: crate::object::INVALID_ID,
            is_safe_path: false,
            is_approach_path: false,
            repulsors: [crate::object::INVALID_ID; 2],
            path_timestamp: 0,
            queue_for_path_frame: 0,
            desired_speed: FAST_AS_POSSIBLE,
            path_extra_distance: 0.0,
            last_command_source: CommandSource::Ai,
            crate_created: crate::object::INVALID_ID,
            path: None,
            retry_path: false,
            locomotor_goal: LocomotorGoalType::None,
            bump_speed_limit: FAST_AS_POSSIBLE,
            ignore_obstacle: crate::object::INVALID_ID,
            current_victim: crate::object::INVALID_ID,
            deploy_stage: DeployStage::ReadyToMove,
            deploy_frame: 0,
            move_out_of_way: [crate::object::INVALID_ID; 2],
            ignore_collisions_until: 0,
            can_path_through_units: false,
            dozer: None,
            deliver: None,
            deliver_dive_state: crate::ai::deliver::DiveState::Pre,
            completed_waypoint: None,
            jet: None,
            missile: None,
            railed: None,
            flight_deck: None,
            supply_truck: None,
            force_wanting: false,
            preferred_dock: crate::object::INVALID_ID,
            number_boxes: 0,
            worker_as_supply_truck: false,
            chinook: None,
            chinook_pending: None,
            chinook_pending_repair: None,
            airfield_for_healing: crate::object::INVALID_ID,
            chinook_to_land: false,
            chinook_waiting: false,
            assault_transport: None,
            allowed_to_chase: false,
            hack_pending: None,
        };
        state.choose_locomotor_set(
            data,
            LOCOMOTORSET_NORMAL,
            refs.locomotors,
            now,
            random,
            refs.origin_surfaces,
        );
        Ok(state)
    }

    /// `isIdle`, of whichever AI: `JetAIUpdate`'s never claims to be while
    /// a command waits, briefly idle though it may be between takeoff and
    /// landing.
    pub fn is_idle(&self) -> bool {
        self.is_idle_with_waiting(self.chinook_waiting)
    }

    /// [`Self::is_idle`], with whether the Chinook's container has anyone
    /// wanting to enter or leave it given as of now rather than as of its
    /// last update.
    pub fn is_idle_with_waiting(&self, chinook_waiting: bool) -> bool {
        // ChinookAIUpdate::isIdle: scripts rely on it never claiming to be
        // idle briefly between take-off or landing and what comes next.
        if self.chinook_pending.is_some()
            || self.chinook_pending_repair.is_some()
            || self.hack_pending.is_some()
            || (self.chinook == Some(ChinookFlightStatus::Landed) && chinook_waiting)
        {
            return false;
        }
        !self.jet.as_ref().is_some_and(|j| j.has_pending_command) && self.is_idle_base()
    }

    /// `AIUpdateInterface::isIdle`: in the idle state (a machine not made
    /// yet counts too).
    pub fn is_busy(&self) -> bool {
        self.machine
            .as_ref()
            .is_some_and(|m| m.state == AiStateId::Busy)
    }

    /// `AIUpdateInterface::isIdle` itself, whatever overrides it.
    pub fn is_idle_base(&self) -> bool {
        self.machine
            .as_ref()
            .is_none_or(|m| matches!(m.state, AiStateId::Idle | AiStateId::Stateless))
    }

    /// `AIUpdateInterface::isMoving`: not idle, and with a locomotor goal
    /// or moving.
    /// `setCanPathThroughUnits`: allowing it also clears the stuck flag
    /// (`AIUpdate.h`), so a stuck unit told to path through others is no
    /// longer stuck.
    pub(crate) fn set_can_path_through_units(&mut self, can: bool) {
        self.can_path_through_units = can;
        if can {
            self.is_blocked_and_stuck = false;
        }
    }

    pub fn is_moving(&self) -> bool {
        !self.is_idle() && (self.locomotor_goal != LocomotorGoalType::None || self.is_moving)
    }

    /// `chooseLocomotorSet` (the normal set is the upgraded one once the
    /// locomotors are upgraded) and `chooseLocomotorSetExplicit`: a set
    /// the template names replaces the current one, its locomotors made
    /// in order, and the current locomotor is chosen from it for the
    /// surfaces the pathfinder's cell under the object accepts.
    pub(crate) fn choose_locomotor_set(
        &mut self,
        data: &AiUpdateModuleData,
        set: usize,
        locomotors: &LocomotorStore,
        now: u32,
        random: &mut Random,
        surfaces: Option<u32>,
    ) -> bool {
        self.choose_locomotor_set_noting_change(data, set, locomotors, now, random, surfaces)
            .is_some()
    }

    /// [`Self::choose_locomotor_set`], returning `None` for a set the
    /// template does not name and otherwise whether the current locomotor
    /// changed. `chooseLocomotorSetExplicit` empties `m_curLocomotor`, so a
    /// new set's first pick always differs from the one before unless none
    /// is found; `chooseGoodLocomotorFromCurrentSet` then has the object's
    /// group recompute its speed (`reference/ea-AIUpdate.cpp:837-891`).
    /// The caller marks the group ([`crate::object::ObjectList::
    /// recompute_group_speed_of`]).
    pub(crate) fn choose_locomotor_set_noting_change(
        &mut self,
        data: &AiUpdateModuleData,
        set: usize,
        locomotors: &LocomotorStore,
        now: u32,
        random: &mut Random,
        surfaces: Option<u32>,
    ) -> Option<bool> {
        // JetAIUpdate::chooseLocomotorSet: on the ground it taxis, then it
        // keeps to its attack or return locomotors.
        let set = match &self.jet {
            Some(j) if !j.allow_air_loco => LOCOMOTORSET_TAXIING,
            Some(j) if j.attack_loco_expire_frame != 0 => j.attacking_locomotor,
            Some(j) if j.use_special_return_loco => j.returning_locomotor,
            // ChinookAIUpdate::chooseLocomotorSet.
            _ if self.chinook == Some(ChinookFlightStatus::Landed) => LOCOMOTORSET_TAXIING,
            _ => set,
        };
        let set = if set == LOCOMOTORSET_NORMAL && self.upgraded_locomotors {
            LOCOMOTORSET_NORMAL_UPGRADED
        } else {
            set
        };
        if self.current_locomotor_set == Some(set) {
            return Some(false);
        }
        if data.named_locomotor_sets & (1 << set) == 0 {
            return None;
        }
        self.locomotor_set = LocomotorSet::default();
        for &key in &data.locomotor_sets[set] {
            self.locomotor_set.add(key, locomotors, now, random);
        }
        self.current_locomotor_set = Some(set);
        self.choose_good_locomotor(locomotors, surfaces);
        Some(self.current_locomotor.is_some())
    }

    /// `chooseGoodLocomotorFromCurrentSet` with no locomotor before it,
    /// as after choosing a set: the first locomotor for the surfaces
    /// (`chooseBestLocomotorForPosition`), or else the first for the
    /// ground, as for an object made inside an obstacle.
    fn choose_good_locomotor(&mut self, store: &LocomotorStore, surfaces: Option<u32>) {
        let Some(surfaces) = surfaces else {
            self.current_locomotor = None;
            self.current_locomotor_known = false;
            return;
        };
        let find = |mask: u32| {
            self.locomotor_set.locomotors.iter().position(|l| {
                store.templates.get(&l.template).map_or(0, |t| t.surfaces) & mask != 0
            })
        };
        self.current_locomotor = find(surfaces).or_else(|| find(surface!("GROUND")));
        self.current_locomotor_known = true;
    }

    /// `setLocomotorUpgrade`: the normal set is chosen again if current.
    /// Returns whether the current locomotor changed.
    pub(crate) fn set_locomotor_upgrade(
        &mut self,
        data: &AiUpdateModuleData,
        upgraded: bool,
        locomotors: &LocomotorStore,
        now: u32,
        random: &mut Random,
        surfaces: Option<u32>,
    ) -> bool {
        self.upgraded_locomotors = upgraded;
        if matches!(
            self.current_locomotor_set,
            Some(LOCOMOTORSET_NORMAL | LOCOMOTORSET_NORMAL_UPGRADED)
        ) {
            return self
                .choose_locomotor_set_noting_change(
                    data,
                    LOCOMOTORSET_NORMAL,
                    locomotors,
                    now,
                    random,
                    surfaces,
                )
                .unwrap_or(false);
        }
        false
    }

    /// `resetNextMoodCheckTime`.
    pub(crate) fn reset_next_mood_check_time(&mut self, now: u32, force_idle_frames: u32) {
        self.next_mood_check_time = now.wrapping_add(force_idle_frames);
        self.randomly_offset_mood_check = true;
    }

    /// An `AIAttackMoveStateMachine`'s `AIIdleState::onEnter`: the sub-
    /// machine's idle state resets the AI's mood check, then draws its own
    /// sleep offset into the sub-machine's `m_initialSleepOffset`, which
    /// the machine keeps for its later idle updates. Returns the draw.
    pub(crate) fn enter_attack_idle(
        &mut self,
        random: &mut Random,
        now: u32,
        force_idle_frames: u32,
        which: AttackIdleMachine,
    ) -> u16 {
        self.reset_next_mood_check_time(now, force_idle_frames);
        let offset = random.inclusive_i32(0, IDLE_COUNTDOWN_DELAY) as u16;
        let machine = self.machine.as_mut().expect("a machine");
        match which {
            AttackIdleMachine::AttackMove => machine.attack_move_idle_sleep_offset = offset,
            AttackIdleMachine::FollowTeam => machine.attack_follow_team_idle_sleep_offset = offset,
            AttackIdleMachine::FollowIndividuals => {
                machine.attack_follow_individuals_idle_sleep_offset = offset
            }
        }
        offset
    }

    /// The sub-machine's offset just drawn, exchanged with the main idle
    /// state's when both idles were entered in the same transition: the
    /// port draws the main state's offset before it can see that the
    /// submachine's `onExit` ran first, so it swaps the two values to keep
    /// the offsets the original keeps. Both idles reset the mood check to
    /// the same time, so only the offsets differ.
    pub(crate) fn swap_attack_idle_offset_with_main(&mut self, which: AttackIdleMachine) {
        let machine = self.machine.as_mut().expect("a machine");
        let main = machine.idle_initial_sleep_offset;
        let sub = match which {
            AttackIdleMachine::AttackMove => &mut machine.attack_move_idle_sleep_offset,
            AttackIdleMachine::FollowTeam => &mut machine.attack_follow_team_idle_sleep_offset,
            AttackIdleMachine::FollowIndividuals => {
                &mut machine.attack_follow_individuals_idle_sleep_offset
            }
        };
        machine.idle_initial_sleep_offset = *sub;
        *sub = main;
    }
}

impl Module {
    /// `onObjectCreated` of a behavior module, for the ported ones: an AI
    /// module makes its state machine and enters the idle state, which
    /// draws its sleep offset; a jet then leaves the air locomotors for
    /// its taxiing set, no longer allowed to fly. Returns
    /// whether the idle state was entered, which resets the mood check of
    /// the object's AI module (the last one made).
    pub(crate) fn on_object_created(
        &mut self,
        data: &ModuleData,
        refs: &BehaviorRefs<'_>,
        random: &mut Random,
    ) -> bool {
        let ModuleState::Ai(state) = &mut self.state else {
            return false;
        };
        let ai = data.ai_update().expect("AI module data");
        if state.machine.is_none() {
            // `AIStateMachine`'s constructor defines `AI_ATTACK_MOVE_TO` and
            // the two `AI_ATTACKFOLLOW_WAYPOINT_PATH_*` states before the
            // machine is initialized, in that order. Each of their state
            // constructors makes an `AIAttackMoveStateMachine` and calls
            // `initDefaultState`, whose default `AI_IDLE` state draws its own
            // `m_initialSleepOffset` (`reference/ea-AIStates.cpp:690-696`,
            // `:3518-3519`, `:4373-4374`, `:1328`). Keep the three offsets in
            // the order the sub-machines are constructed; the main machine
            // then enters its own idle state for the fourth draw.
            let attack_move_idle_sleep_offset =
                random.inclusive_i32(0, IDLE_COUNTDOWN_DELAY) as u16;
            let attack_follow_team_idle_sleep_offset =
                random.inclusive_i32(0, IDLE_COUNTDOWN_DELAY) as u16;
            let attack_follow_individuals_idle_sleep_offset =
                random.inclusive_i32(0, IDLE_COUNTDOWN_DELAY) as u16;
            let offset = random.inclusive_i32(0, IDLE_COUNTDOWN_DELAY);
            state.machine = Some(AiMachine {
                idle_initial_sleep_offset: offset as u16,
                idle_inited: true,
                follow_path_adjusts: [true; 2],
                attack_move_instance: None,
                follow_path_retry_count: [10; 2],
                attack_move_idle_sleep_offset,
                attack_follow_team_idle_sleep_offset,
                attack_follow_individuals_idle_sleep_offset,
                sleep_till: 0,
                state: AiStateId::Idle,
                goal_position: [0.0; 3],
                goal_object: crate::object::INVALID_ID,
                goal_path: Vec::new(),
                temporary: None,
            });
        }
        if let ModuleData::JetAiUpdate(_) = data {
            if let Some(jet) = state.jet.as_mut() {
                jet.allow_air_loco = false;
            }
            let surfaces = refs.origin_surfaces;
            state.choose_locomotor_set(
                ai,
                LOCOMOTORSET_TAXIING,
                refs.locomotors,
                refs.now,
                random,
                surfaces,
            );
        }
        true
    }
}

/// The `SlowDeathBehaviorModuleData` part of slow death module data.
pub(crate) fn slow_death(data: &ModuleData) -> Option<&SlowDeathBehaviorModuleData> {
    Some(match data {
        ModuleData::SlowDeath(d) => d,
        ModuleData::JetSlowDeath(d) => &d.slow_death,
        ModuleData::HelicopterSlowDeath(d) => &d.slow_death,
        ModuleData::BattleBusSlowDeath(d) => &d.slow_death,
        ModuleData::NeutronMissileSlowDeath(d) => &d.slow_death,
        _ => return None,
    })
}

/// One of an object's modules, in `m_behaviors` order.
#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    pub kind: ModuleKind,
    /// The schedule of an update module.
    pub update: Option<UpdateSchedule>,
    /// The upgrade mux of an upgrade module.
    pub upgrade: Option<UpgradeMux>,
    pub state: ModuleState,
    /// The exit interface's `m_rallyPoint`, on the production exits that
    /// keep one (`DefaultProductionExitUpdate`, `QueueProductionExitUpdate`,
    /// `SupplyCenterProductionExitUpdate` and `ParkingPlaceBehavior`), and
    /// `OpenContain`'s on a contain module that is its object's exit
    /// interface.
    /// `None` until `setRallyPoint`, as the constructors leave it.
    pub rally_point: Option<[f32; 3]>,
}

/// What behavior module constructors read besides their data.
pub(crate) struct BehaviorRefs<'a> {
    pub locomotors: &'a LocomotorStore,
    pub geometry: &'a GeometryInfo,
    /// `GameLogic::getFrame`.
    pub now: u32,
    /// `GlobalData::m_baseRegenHealthPercentPerSecond`.
    pub base_regen_health_percent_per_second: f32,
    pub thing: &'a ThingTemplate,
    pub body: BodyGlobals,
    /// The surfaces the pathfinder's cell at the origin accepts, if
    /// known, which pick an AI module's current locomotor.
    pub origin_surfaces: Option<u32>,
    pub special_powers: &'a oxide_hour_data::special_power::SpecialPowerStore,
    /// The status the object is made with.
    pub status: u128,
    pub weapons: &'a oxide_hour_data::weapon::WeaponStore,
    /// `getControllingPlayer`, present while a new object's modules are
    /// constructed and absent once they are, as `onObjectCreated` may
    /// change the players.
    pub player: Option<&'a mut Player>,
}

/// Behavior modules derived from `AIUpdateInterface`, which update in
/// the initial phase.
pub(crate) const AI_UPDATE_MODULES: [&[u8]; 15] = [
    b"AIUpdateInterface",
    b"AssaultTransportAIUpdate",
    b"ChinookAIUpdate",
    b"DeliverPayloadAIUpdate",
    b"DeployStyleAIUpdate",
    b"DozerAIUpdate",
    b"FlightDeckBehavior",
    b"HackInternetAIUpdate",
    b"JetAIUpdate",
    b"MissileAIUpdate",
    b"RailedTransportAIUpdate",
    b"SupplyTruckAIUpdate",
    b"TransportAIUpdate",
    b"WanderAIUpdate",
    b"WorkerAIUpdate",
];

/// `getUpdatePhase` of a made behavior module, by its module name: AI
/// modules first, then physics (`PhysicsBehavior` and `RailroadBehavior`,
/// derived from it), then everything else.
pub fn behavior_update_phase(name: &[u8]) -> Phase {
    if AI_UPDATE_MODULES.contains(&name) {
        Phase::Initial
    } else if name == b"PhysicsBehavior" || name == b"RailroadBehavior" {
        Phase::Physics
    } else {
        Phase::Normal
    }
}

impl Module {
    /// `getUpdatePhase` of the made module.
    pub fn update_phase(&self, nuggets: &[ModuleNugget]) -> Phase {
        match self.kind {
            ModuleKind::Helper(Helper::WeaponStatus | Helper::FiringTracker) => Phase::Final,
            ModuleKind::Helper(_) => Phase::Normal,
            ModuleKind::Behavior(index) => behavior_update_phase(&nuggets[index].name),
        }
    }

    /// A helper's constructor. Those derived from `ObjectHelper` sleep
    /// forever in its constructor, in its (normal) phase; the weapon status
    /// helper then wakes next frame in its own final phase. The firing
    /// tracker, an `UpdateModule` itself, sleeps forever in its final
    /// phase. The defection helper stays asleep in the normal phase until
    /// `ObjectDefectionHelper::startDefectionTimer` wakes it.
    pub(crate) fn helper(helper: Helper, now: u32) -> Self {
        let mut update = UpdateSchedule::default();
        if helper == Helper::FiringTracker {
            update.set_wake_frame_unlisted(now, UPDATE_SLEEP_FOREVER, Phase::Final);
        } else {
            update.set_wake_frame_unlisted(now, UPDATE_SLEEP_FOREVER, Phase::Normal);
        }
        if helper == Helper::WeaponStatus {
            update.set_wake_frame_unlisted(now, UPDATE_SLEEP_NONE, Phase::Final);
        }
        // TempWeaponBonusHelper.cpp: no condition and no timer, asleep.
        // StatusDamageHelper.cpp: no status and no timer, asleep.
        let state = match helper {
            Helper::TempWeaponBonus => ModuleState::TempWeaponBonus {
                current_bonus: -1,
                frame_to_remove: 0,
            },
            Helper::StatusDamage => {
                ModuleState::StatusDamage(crate::status_damage::StatusDamageHelper::new())
            }
            _ => ModuleState::Helper,
        };
        Self {
            kind: ModuleKind::Helper(helper),
            update: Some(update),
            upgrade: None,
            state,
            rally_point: None,
        }
    }

    /// A behavior module's constructor, for the ported ones; the others
    /// are [`ModuleState::Unported`].
    pub(crate) fn behavior(
        index: usize,
        nugget: &ModuleNugget,
        data: &ModuleData,
        refs: &mut BehaviorRefs<'_>,
        random: &mut Random,
        changes: &mut ObjectChanges,
    ) -> io::Result<Self> {
        let now = refs.now;
        let mut update =
            (nugget.interfaces & MODULEINTERFACE_UPDATE != 0).then(UpdateSchedule::default);
        let phase = behavior_update_phase(&nugget.name);
        let mut upgrade = None;
        if nugget.interfaces & MODULEINTERFACE_UPGRADE != 0 {
            if data.upgrade_mux().is_none() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "an upgrade module without upgrade mux data",
                ));
            }
            upgrade = Some(UpgradeMux::default());
        }
        // giveSelfUpgrade in a constructor; its upgrade FX and removals
        // are not ported.
        let mut give_self_upgrade = || {
            if let Some(upgrade) = upgrade.as_mut() {
                upgrade.executed = true;
            }
        };
        let mut wake = |delay: u32| {
            if let Some(update) = update.as_mut() {
                update.set_wake_frame_unlisted(now, delay, phase);
            }
        };
        let body =
            |data: &ActiveBodyModuleData, changes: &mut ObjectChanges, refs: &BehaviorRefs<'_>| {
                let immortal = nugget.name == b"ImmortalBody";
                ModuleState::ActiveBody(ActiveBody::new(
                    data, immortal, refs.thing, &refs.body, changes,
                ))
            };
        let state = match data {
            ModuleData::ActiveBody(d) => body(d, changes, refs),
            ModuleData::HiveStructureBody(d) => body(&d.body, changes, refs),
            ModuleData::ProductionUpdate(_) => ModuleState::Production(Box::default()),
            ModuleData::WaveGuideUpdate(_) => ModuleState::WaveGuide(Box::default()),
            ModuleData::BridgeBehavior(_) => ModuleState::Bridge {
                towers: [crate::object::INVALID_ID; 4],
                death_frame: 0,
            },
            ModuleData::OverlordContain(_) => ModuleState::Overlord(Box::default()),
            ModuleData::TransportContain(_)
            | ModuleData::RiderChangeContain(_)
            | ModuleData::InternetHackContain(_)
            | ModuleData::HelixContain(_) => ModuleState::Transport(Box::default()),
            ModuleData::GarrisonContain(_) => ModuleState::Garrison(Box::default()),
            ModuleData::CaveContain(d) => {
                ModuleState::Cave(crate::contain::CaveState::new(d.cave_index))
            }
            ModuleData::HealContain(_) | ModuleData::TunnelContain(_) => ModuleState::OpenContain {
                door_close_countdown: 0,
                condition_state: 0,
            },
            ModuleData::UndeadBody(d) => body(&d.body, changes, refs),
            _ if data.special_power_module().is_some() => {
                let power = data
                    .special_power_module()
                    .expect("special power module data");
                let store = refs.special_powers;
                let status = refs.status;
                let player = refs
                    .player
                    .as_deref_mut()
                    .expect("a new object's controlling player");
                ModuleState::SpecialPower(crate::special_power::SpecialPowerTimer::new(
                    store, power, status, now, player,
                )?)
            }
            ModuleData::MissileLauncherBuildingUpdate(_) => {
                ModuleState::MissileLauncher(Default::default())
            }
            ModuleData::ParticleUplinkCannonUpdate(_) => {
                ModuleState::Uplink(crate::special_power::Uplink::default())
            }
            // SpectreGunshipUpdate.cpp and SpectreGunshipDeploymentUpdate.cpp:
            // their state, with the gunship's power and satellite set in
            // onObjectCreated.
            ModuleData::SpectreGunshipUpdate(_) => ModuleState::Spectre(Box::default()),
            ModuleData::SpectreGunshipDeploymentUpdate(_) => {
                ModuleState::SpectreDeployment(Box::default())
            }
            // PropagandaTowerBehavior.cpp: no scan yet, waking next frame.
            ModuleData::PropagandaTowerBehavior(_) => {
                wake(UPDATE_SLEEP_NONE);
                ModuleState::PropagandaTower(crate::propaganda::PropagandaTower::default())
            }
            _ if nugget.name == b"BridgeTowerBehavior" => ModuleState::BridgeTower {
                bridge: crate::object::INVALID_ID,
                tower_type: 0,
            },
            _ if nugget.name == b"InactiveBody" => {
                changes.effectively_dead = true;
                ModuleState::InactiveBody { die_called: false }
            }
            // AutoHealBehavior.cpp: an active one gives itself its upgrade
            // (waking next frame), then picks a random first heal.
            ModuleData::AutoHealBehavior(d) => {
                if d.initially_active {
                    give_self_upgrade();
                    wake(UPDATE_SLEEP_NONE);
                    wake(random.inclusive_i32(1, d.healing_delay as i32) as u32);
                } else {
                    wake(UPDATE_SLEEP_FOREVER);
                }
                ModuleState::AutoHeal {
                    soonest_heal_frame: 0,
                    stopped: false,
                }
            }
            // HordeUpdate.cpp.
            ModuleData::HordeUpdate(d) => {
                wake(random.inclusive_i32(1, d.update_rate as i32) as u32);
                ModuleState::Horde {
                    in_horde: false,
                    has_flag: false,
                    last_horde_refresh_frame: now,
                    true_horde_member: false,
                }
            }
            // StealthDetectorUpdate.cpp.
            ModuleData::StealthDetectorUpdate(d) => {
                let enabled = !d.initially_disabled;
                if enabled {
                    wake(random.inclusive_i32(1, d.update_rate as i32) as u32);
                } else {
                    wake(UPDATE_SLEEP_FOREVER);
                }
                ModuleState::StealthDetector { enabled }
            }
            // AnimationSteeringUpdate.cpp: going straight, and no wake
            // frame.
            ModuleData::AnimationSteeringUpdate(_) => ModuleState::AnimationSteering {
                current_turn_anim: 0,
                next_transition_frame: 0,
            },
            // EnemyNearUpdate.cpp and CheckpointUpdate.cpp: a random scan
            // delay, and no wake frame.
            ModuleData::EnemyNearUpdate(d) => ModuleState::EnemyNear {
                enemy_near: false,
                enemy_scan_delay: random.inclusive_i32(0, d.enemy_scan_delay_time as i32) as u32,
            },
            ModuleData::CheckpointUpdate(d) => ModuleState::Checkpoint {
                ally_near: false,
                enemy_near: false,
                enemy_scan_delay: random.inclusive_i32(0, d.enemy_scan_delay_time as i32) as u32,
                max_minor_radius: refs.geometry.minor_radius,
            },
            // AIUpdate.cpp: the base constructor, which wakes next frame
            // in the initial phase. The derived modules' constructors
            // (FlightDeckBehavior's waking next frame too, already so) and
            // the supply truck's state machine are not ported, beyond
            // its default busy state, whose transitions find no AI on the
            // object yet (a supply truck's, a Chinook's, flying as it
            // starts, and a worker's). A dozer's
            // makes its primary machine, entering the idle state: idle
            // from now, it may go clear mines (a weapon set flag; the
            // weapons it picks are not modelled). A worker's makes the
            // same, and its worker machine acts as a dozer, while its
            // supply truck machine stays busy: the object has no AI yet
            // for their transitions to ask about.
            _ if data.ai_update().is_some() => {
                let ai = data.ai_update().expect("AI module data");
                let mut state = AiState::new(ai, refs, now, random)?;
                if let ModuleData::JetAiUpdate(d) = data {
                    state.jet = Some(Jet {
                        allow_air_loco: false,
                        has_producer_location: false,
                        producer_location: [0.0; 3],
                        return_to_base_frame: 0,
                        takeoff_in_progress: false,
                        landing_in_progress: false,
                        taxi_in_progress: false,
                        allow_circling: false,
                        use_special_return_loco: false,
                        has_pending_command: false,
                        allow_interrupt_for_reload: false,
                        choose_taxi_set: false,
                        most_recent_command: None,
                        attack_loco_expire_frame: 0,
                        attackers_miss_expire_frame: 0,
                        sneaky_offset_when_attacking: d.sneaky_offset_when_attacking,
                        attacking_locomotor: d.attacking_locomotor,
                        returning_locomotor: d.returning_locomotor,
                        landing_pos_for_helipad: [0.0; 3],
                    });
                }
                if let ModuleData::MissileAiUpdate(d) = data {
                    state.missile = Some(Box::new(crate::ai::missile::Missile::new(d, now)));
                }
                if let ModuleData::FlightDeckBehavior(_) = data {
                    state.flight_deck = Some(FlightDeck {
                        got_info: false,
                        has_payload: false,
                        spaces: Vec::new(),
                        runways: Vec::new(),
                        next_cleanup_frame: 0,
                        started_production_frame: UPDATE_SLEEP_FOREVER,
                        next_allowed_production_frame: 0,
                        healing: Vec::new(),
                        next_heal_frame: UPDATE_SLEEP_FOREVER,
                        designated_command: None,
                        designated_target: crate::object::INVALID_ID,
                        designated_position: [0.0; 3],
                        next_launch_wave_frame: [0; 2],
                        ramp_up_frame: [0; 2],
                        catapult_system_frame: [0; 2],
                        lower_ramp_frame: [0; 2],
                        ramp_up: [false; 2],
                    });
                }
                if let ModuleData::RailedTransportAiUpdate(_) = data {
                    state.railed = Some(RailedTransport {
                        in_transit: false,
                        paths: [(0, 0); 32],
                        num_paths: 0,
                        current_path: -1,
                        waypoint_data_loaded: false,
                    });
                }
                if let ModuleData::SupplyTruckAiUpdate(_)
                | ModuleData::ChinookAiUpdate(_)
                | ModuleData::WorkerAiUpdate(_) = data
                {
                    state.supply_truck = Some(SupplyTruckState::Busy);
                }
                if let ModuleData::AssaultTransportAiUpdate(_) = data {
                    state.assault_transport = Some(AssaultTransport::default());
                }
                if let ModuleData::ChinookAiUpdate(_) = data {
                    state.chinook = Some(ChinookFlightStatus::Flying);
                }
                if let ModuleData::DozerAiUpdate(_) | ModuleData::WorkerAiUpdate(_) = data {
                    state.dozer = Some(DozerIdle {
                        idle_too_long_timestamp: now,
                        is_marked_as_idle: false,
                        idle_player_number: 0,
                        build_task: None,
                        repair_task: None,
                        primary: DozerPrimary::Idle,
                        goal: crate::object::INVALID_ID,
                        goal_position: [0.0; 3],
                    });
                    changes.weapon_set_flags |= WEAPONSET_MINE_CLEARING_DETAIL;
                }
                wake(UPDATE_SLEEP_NONE);
                ModuleState::Ai(Box::new(state))
            }
            // SlavedUpdate.cpp: no slaver until enslaved.
            ModuleData::SlavedUpdate(_) => ModuleState::Slaved {
                slaver: 0,
                guard_point_offset: [0.0; 3],
                frames_to_wait: 0,
                repair_state: 0,
                repairing: false,
            },
            // SpawnPointProductionExitUpdate.cpp: its bones are found when
            // first asked for a door; it never updates.
            ModuleData::SpawnPointProductionExitUpdate(_) => {
                wake(UPDATE_SLEEP_FOREVER);
                ModuleState::SpawnPointExit(Box::default())
            }
            // MobMemberSlavedUpdate.cpp: a wait, then a personal color the
            // drawable no longer uses.
            ModuleData::MobMemberSlavedUpdate(_) => {
                let frames_to_wait = random.inclusive_i32(0, 20);
                let mut personal_color = [0.0; 3];
                for channel in &mut personal_color {
                    *channel = random.real_f32(0.2, 0.4);
                }
                ModuleState::MobMemberSlaved {
                    frames_to_wait,
                    personal_color,
                    is_self_tasking: false,
                    catch_up_crisis_timer: 0,
                    slaver: crate::object::INVALID_ID,
                    primary_victim: crate::object::INVALID_ID,
                }
            }
            // ParachuteContain.cpp: random pitch and roll rates, and the
            // object is parachuting.
            ModuleData::ParachuteContain(d) => {
                let pitch_rate = random.real_f32(-d.pitch_rate_max, d.pitch_rate_max);
                let roll_rate = random.real_f32(-d.roll_rate_max, d.roll_rate_max);
                changes.status |= OBJECT_STATUS_PARACHUTING;
                ModuleState::ParachuteContain(Box::new(crate::parachute::Parachute::new(
                    pitch_rate, roll_rate,
                )))
            }
            // EMPUpdate.cpp: frames from now through a float, a random
            // target scale, then a random orientation for the object.
            ModuleData::EMPUpdate(d) => {
                let die_frame = real_to_unsigned_int(now.wrapping_add(d.life_frames) as f32);
                let tint_env_play_frame =
                    real_to_unsigned_int(now.wrapping_add(d.start_fade_frame) as f32);
                let target_scale = random.real_f32(d.target_scale_min, d.target_scale_max);
                let pi = std::f32::consts::PI;
                changes.orientation = Some(random.real_f32(-pi, pi));
                ModuleState::Emp {
                    current_scale: d.start_scale,
                    die_frame,
                    tint_env_play_frame,
                    tint_env_fade_frames: die_frame.wrapping_sub(tint_env_play_frame),
                    target_scale,
                }
            }
            // EMPUpdate.cpp's LeafletDropBehavior: `m_fxFired` starts false
            // and `m_startFrame` is now plus `Delay`. Its particle system is
            // the client's; the default wake (this frame, or frame 1 at the
            // start) is the original's schedule.
            ModuleData::LeafletDropBehavior(d) => ModuleState::Leaflet {
                start_frame: now.wrapping_add(d.delay_frames),
                fx_fired: false,
            },
            // DeletionUpdate.cpp and LifetimeUpdate.cpp.
            ModuleData::DeletionUpdate(d) => {
                let delay = calc_sleep_delay(d.min_frames, d.max_frames, random);
                wake(delay);
                ModuleState::Deletion {
                    die_frame: now.wrapping_add(delay),
                }
            }
            ModuleData::LifetimeUpdate(d) => {
                let (min, max) = match changes.hulk_lifetime {
                    Some(frames) => (frames, frames),
                    None => (d.min_frames, d.max_frames),
                };
                let delay = calc_sleep_delay(min, max, random);
                wake(delay);
                ModuleState::Lifetime {
                    die_frame: now.wrapping_add(delay),
                }
            }
            ModuleData::OCLUpdate(_) => ModuleState::Ocl(OclUpdate::default()),
            // FireOCLAfterWeaponCooldownUpdate.cpp: invalid until its first
            // update, with no shots counted.
            ModuleData::FireOCLAfterWeaponCooldownUpdate(_) => {
                ModuleState::FireOclAfterWeaponCooldown(
                    fire_ocl::FireOclAfterWeaponCooldown::default(),
                )
            }
            ModuleData::AutoDepositUpdate(d) => ModuleState::AutoDeposit(AutoDeposit::new(d, now)),
            // StealthUpdate.cpp: its pulse phase is a client random value.
            ModuleData::StealthUpdate(d) => {
                if d.innate_stealth {
                    changes.status |= OBJECT_STATUS_CAN_STEALTH;
                }
                wake(if d.granted_by_special_power {
                    UPDATE_SLEEP_FOREVER
                } else {
                    UPDATE_SLEEP_NONE
                });
                ModuleState::Stealth {
                    stealth_allowed_frame: now.wrapping_add(d.stealth_delay),
                    enabled: !d.team_disguised,
                    detection_expires_frame: 0,
                    next_black_market_check_frame: 0,
                    frames_granted: 0,
                    disguise_as_template: None,
                    disguise_as_player_index: -1,
                    transitioning_to_disguise: false,
                    disguised: false,
                    disguise_transition_frames: 0,
                    disguise_halfpoint_reached: false,
                    drawable_template: None,
                }
            }
            // FireWeaponWhenDeadBehavior.cpp: an active one gives itself its
            // upgrade. It does not update.
            ModuleData::FireWeaponWhenDeadBehavior(d) => {
                if d.initially_active {
                    give_self_upgrade();
                }
                ModuleState::Unported
            }
            // FireWeaponWhenDamagedBehavior.cpp: an active one gives itself
            // its upgrade (waking next frame), then sleeps unless it has a
            // continuous weapon. Its weapons start reloading.
            ModuleData::FireWeaponWhenDamagedBehavior(d) => {
                let reloading = |key: Option<oxide_hour_core::name_key::NameKey>| {
                    key.and_then(|key| refs.weapons.get(key))
                        .map(|template| crate::weapon::Weapon::reloading(template, now))
                };
                if d.initially_active {
                    give_self_upgrade();
                    wake(UPDATE_SLEEP_NONE);
                }
                let continuous = d.continuous_weapon_pristine.is_some()
                    || d.continuous_weapon_damaged.is_some()
                    || d.continuous_weapon_really_damaged.is_some()
                    || d.continuous_weapon_rubble.is_some();
                wake(if d.initially_active && continuous {
                    UPDATE_SLEEP_NONE
                } else {
                    UPDATE_SLEEP_FOREVER
                });
                ModuleState::FireWhenDamaged {
                    reaction: Box::new([
                        reloading(d.reaction_weapon_pristine),
                        reloading(d.reaction_weapon_damaged),
                        reloading(d.reaction_weapon_really_damaged),
                        reloading(d.reaction_weapon_rubble),
                    ]),
                    continuous: Box::new([
                        reloading(d.continuous_weapon_pristine),
                        reloading(d.continuous_weapon_damaged),
                        reloading(d.continuous_weapon_really_damaged),
                        reloading(d.continuous_weapon_rubble),
                    ]),
                }
            }
            // FireWeaponUpdate.cpp: its weapon, loaded.
            ModuleData::FireWeaponUpdate(d) => ModuleState::FireWeapon {
                weapon: d
                    .weapon
                    .and_then(|key| refs.weapons.get(key))
                    .map(|template| crate::weapon::Weapon::loaded(template, now)),
                initial_delay_frame: now + d.initial_delay_frames,
            },
            // PilotFindVehicleUpdate.cpp: wakes next frame.
            ModuleData::PilotFindVehicleUpdate(_) => {
                wake(UPDATE_SLEEP_NONE);
                ModuleState::PilotFindVehicle {
                    did_move_to_base: false,
                }
            }
            // ParkingPlaceBehavior.cpp: no heal is due, waking next frame.
            ModuleData::ParkingPlaceBehavior(_) => {
                wake(UPDATE_SLEEP_NONE);
                ModuleState::ParkingPlace(ParkingPlace {
                    got_info: false,
                    spaces: Vec::new(),
                    runways: Vec::new(),
                    healing: Vec::new(),
                    next_heal_frame: UPDATE_SLEEP_FOREVER,
                })
            }
            // PointDefenseLaserUpdate.cpp: waking next frame.
            ModuleData::PointDefenseLaserUpdate(_) => {
                wake(UPDATE_SLEEP_NONE);
                ModuleState::PointDefenseLaser {
                    best_target: crate::object::INVALID_ID,
                    in_range: false,
                    next_scan_frames: 0,
                    next_shot_available_in_frames: 0,
                }
            }
            // CleanupHazardUpdate.cpp: its weapon is looked up in
            // onObjectCreated.
            ModuleData::CleanupHazardUpdate(_) => ModuleState::CleanupHazard {
                best_target: crate::object::INVALID_ID,
                next_scan_frames: 0,
                next_shot_available_in_frames: 0,
                in_range: false,
                move_range: 0.0,
                pos: [0.0; 3],
            },
            // RadarUpdate.cpp.
            ModuleData::RadarUpdate(_) => ModuleState::Radar {
                radar_active: false,
                extend_done_frame: 0,
                extend_complete: false,
            },
            // GrantUpgradeCreate.cpp: granted as it is built.
            ModuleData::GrantUpgradeCreate(_) => ModuleState::Create {
                need_to_run_on_build_complete: true,
            },
            // LockWeaponCreate.cpp: locks its slot as it is built.
            ModuleData::LockWeaponCreate(_) => ModuleState::Create {
                need_to_run_on_build_complete: true,
            },
            // SupplyCenterCreate.cpp: known to the players as it is built.
            _ if nugget.name == b"SupplyCenterCreate" => ModuleState::Create {
                need_to_run_on_build_complete: true,
            },
            // SpecialPowerCreate.cpp: starts its object's special powers'
            // countdowns as it is built.
            _ if nugget.name == b"SpecialPowerCreate" => ModuleState::Create {
                need_to_run_on_build_complete: true,
            },
            // PreorderCreate.cpp, SupplyWarehouseCreate.cpp and
            // VeterancyGainCreate.cpp: `CreateModule`'s flag alone, cleared
            // by `onBuildComplete` with the others'.
            _ if matches!(
                nugget.name.as_slice(),
                b"PreorderCreate" | b"SupplyWarehouseCreate" | b"VeterancyGainCreate"
            ) =>
            {
                ModuleState::Create {
                    need_to_run_on_build_complete: true,
                }
            }
            ModuleData::SupplyWarehouseDockUpdate(d) => ModuleState::Dock(Box::new(
                crate::dock::Dock::new(&d.dock, true, d.starting_boxes),
            )),
            ModuleData::SupplyCenterDockUpdate(d) => {
                ModuleState::Dock(Box::new(crate::dock::Dock::new(&d.dock, false, 0)))
            }
            ModuleData::RepairDockUpdate(d) => {
                let mut dock = crate::dock::Dock::new(&d.dock, false, 0);
                dock.is_repair = true;
                ModuleState::Dock(Box::new(dock))
            }
            // BaseRenerateUpdate.cpp: never, without base regeneration.
            _ if nugget.name == b"BaseRegenerateUpdate" => {
                wake(if refs.base_regen_health_percent_per_second == 0.0 {
                    UPDATE_SLEEP_FOREVER
                } else {
                    UPDATE_SLEEP_NONE
                });
                ModuleState::Scheduled
            }
            // DumbProjectileBehavior.cpp: its constructor sets no wake
            // frame, so `registerObject` lists it for the frame it is made
            // in, and a shell fired from an earlier update moves that frame.
            ModuleData::DumbProjectileBehavior(_) => ModuleState::DumbProjectile(Box::default()),
            // HeightDieUpdate.cpp: its constructor sets no wake frame, so
            // it starts on the first frame with no timer and no last
            // position.
            ModuleData::HeightDieUpdate(_) => ModuleState::HeightDie(Default::default()),
            // SmartBombTargetHomingUpdate.cpp: no target yet, and awake.
            ModuleData::SmartBombTargetHomingUpdate(_) => {
                wake(UPDATE_SLEEP_NONE);
                ModuleState::SmartBombTargetHoming {
                    target_received: false,
                    target: [0.0; 3],
                }
            }
            // NeutronMissileUpdate.cpp: prelaunch, with its no-turn
            // distance from the data.
            ModuleData::NeutronMissileUpdate(d) => ModuleState::NeutronMissile(Box::new(
                crate::ai::missile::NeutronMissile::new(d, now),
            )),
            // MinefieldBehavior.cpp: the AI may not attack a mine.
            ModuleData::MinefieldBehavior(d) => {
                changes.status |= OBJECT_STATUS_NO_ATTACK_FROM_AI;
                wake(UPDATE_SLEEP_NONE);
                ModuleState::Minefield(Box::new(Minefield::new(d)))
            }
            // PhysicsUpdate.cpp; RailroadBehavior derives from it. Both
            // constructors wake next frame (`reference/ea-PhysicsUpdate.cpp:72,234-236`,
            // `reference/ea-RailroadGuideAIUpdate.cpp:105-106`).
            ModuleData::PhysicsBehavior(d) => {
                wake(UPDATE_SLEEP_NONE);
                ModuleState::Physics(Box::new(Physics::new(d)))
            }
            ModuleData::RailroadBehavior(d) => {
                wake(UPDATE_SLEEP_NONE);
                ModuleState::Railroad(Box::new(crate::railroad::Railroad::new(d)))
            }
            // GenerateMinefieldBehavior.cpp: no wake frame.
            ModuleData::GenerateMinefieldBehavior(_) => {
                ModuleState::GenerateMinefield(Box::default())
            }
            // RebuildHoleBehavior.cpp: no wake frame.
            ModuleData::RebuildHoleBehavior(_) => ModuleState::RebuildHole(Default::default()),
            // GrantStealthBehavior.cpp: the scan starts at StartRadius and
            // wakes next frame.
            ModuleData::GrantStealthBehavior(d) => {
                wake(UPDATE_SLEEP_NONE);
                ModuleState::GrantStealth {
                    current_scan_radius: d.start_radius,
                }
            }
            // OverchargeBehavior.cpp: inactive and asleep until enabled.
            ModuleData::OverchargeBehavior(_) => {
                wake(UPDATE_SLEEP_FOREVER);
                ModuleState::Overcharge { active: false }
            }
            // PowerPlantUpdate.cpp: retracted and asleep until a
            // PowerPlantUpgrade or an overcharge extends the rods.
            ModuleData::PowerPlantUpdate(_) => {
                wake(UPDATE_SLEEP_FOREVER);
                ModuleState::PowerPlant { extended: false }
            }
            // ProneUpdate.cpp: no prone frames; it sets no wake frame, so
            // it starts on this frame.
            ModuleData::ProneUpdate(_) => ModuleState::Prone { frames: 0 },
            // BunkerBusterBehavior.cpp: records the AI's current victim in
            // its own `m_victimID`, awake every frame.
            ModuleData::BunkerBusterBehavior(_) => {
                wake(UPDATE_SLEEP_NONE);
                ModuleState::BunkerBuster {
                    victim: crate::object::INVALID_ID,
                }
            }
            _ if WAKE_NEXT_FRAME_MODULES.contains(&nugget.name.as_slice()) => {
                wake(UPDATE_SLEEP_NONE);
                ModuleState::Scheduled
            }
            // SlowDeathBehavior.cpp, also the base of the jet, helicopter,
            // battle bus and neutron missile ones, which set nothing more.
            _ if slow_death(data).is_some() => {
                let d = slow_death(data).expect("slow death data");
                if d.probability_modifier < 1 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "a slow death ProbabilityModifier below 1",
                    ));
                }
                wake(UPDATE_SLEEP_FOREVER);
                ModuleState::SlowDeath(Default::default())
            }
            // ToppleUpdate.cpp: upright, asleep until toppled.
            ModuleData::ToppleUpdate(_) => {
                wake(UPDATE_SLEEP_FOREVER);
                ModuleState::Topple(Default::default())
            }
            // StructureCollapseUpdate.cpp: standing, asleep until it dies.
            ModuleData::StructureCollapseUpdate(_) => {
                wake(UPDATE_SLEEP_FOREVER);
                ModuleState::StructureCollapse(Box::default())
            }
            // StructureToppleUpdate.cpp: standing, asleep until it dies.
            // Its height is captured before death turns the geometry into
            // rubble.
            ModuleData::StructureToppleUpdate(_) => {
                wake(UPDATE_SLEEP_FOREVER);
                ModuleState::StructureTopple(Box::new(
                    crate::structure_topple::StructureTopple::new(
                        crate::collide::max_height_above_position(refs.geometry),
                    ),
                ))
            }
            // TensileFormationUpdate.cpp: enabled or not as the INI says,
            // and it sets no wake frame. Its constructor treats the object
            // as an obstacle while it is still at the origin; its update
            // removes that wall when the formation is hurt.
            ModuleData::TensileFormationUpdate(d) => {
                changes.pathfind_wall = true;
                ModuleState::TensileFormation(Box::new(crate::tensile::TensileFormation::new(
                    d.enabled,
                )))
            }
            // FlammableUpdate.cpp: not aflame, asleep until it is.
            ModuleData::FlammableUpdate(d) => {
                wake(UPDATE_SLEEP_FOREVER);
                ModuleState::Flammable(crate::flammable::Flammable {
                    flame_damage_limit: d.flame_damage_limit,
                    ..Default::default()
                })
            }
            // PoisonedBehavior.cpp: not poisoned, asleep until it is.
            ModuleData::PoisonedBehavior(_) => {
                wake(UPDATE_SLEEP_FOREVER);
                ModuleState::Poisoned(crate::poison::PoisonedState {
                    death_type: oxide_hour_data::armor::DEATH_NAMES
                        .iter()
                        .position(|&n| n == "POISONED")
                        .expect("the poisoned death type"),
                    ..Default::default()
                })
            }
            // StickyBombUpdate.cpp: asleep until it is put on something.
            ModuleData::StickyBombUpdate(_) => {
                wake(UPDATE_SLEEP_FOREVER);
                ModuleState::StickyBomb {
                    target: crate::object::INVALID_ID,
                    die_frame: 0,
                    next_ping_frame: 0,
                }
            }
            // CommandButtonHuntUpdate.cpp: asleep until a script sets its button.
            ModuleData::CommandButtonHuntUpdate(_) => {
                wake(UPDATE_SLEEP_FOREVER);
                ModuleState::CommandButtonHunt { button: None }
            }
            // SpecialAbilityUpdate.cpp: asleep until told of its power.
            ModuleData::SpecialAbilityUpdate(_) => {
                wake(UPDATE_SLEEP_FOREVER);
                ModuleState::SpecialAbility(Box::default())
            }
            // SpyVisionUpdate.cpp: inactive, no timer, asleep forever until
            // a special power, an upgrade or a disable wakes it.
            ModuleData::SpyVisionUpdate(_) => {
                wake(UPDATE_SLEEP_FOREVER);
                ModuleState::SpyVision(Box::default())
            }
            // RadiusDecalUpdate.cpp: no decal, not killed by the attack's
            // end, asleep until an attack nugget makes its decal.
            _ if nugget.name == b"RadiusDecalUpdate" => {
                wake(UPDATE_SLEEP_FOREVER);
                ModuleState::RadiusDecal {
                    kill_when_no_longer_attacking: false,
                }
            }
            _ if SLEEP_FOREVER_MODULES.contains(&nugget.name.as_slice()) => {
                wake(UPDATE_SLEEP_FOREVER);
                ModuleState::Scheduled
            }
            // BoneFXUpdate.cpp: inactive, its timers unset, until its
            // first update.
            ModuleData::BoneFXUpdate(_) => ModuleState::BoneFx(Default::default()),
            // DynamicGeometryInfoUpdate.cpp: both ends of its transition
            // copied, no wake frame, so it starts this frame.
            ModuleData::DynamicGeometryInfoUpdate(d) => {
                ModuleState::DynamicGeometry(crate::frame_updates::DynamicGeometry::new(d))
            }
            // FirestormDynamicGeometryInfoUpdate.cpp: the same transition,
            // plus its damage frame.
            ModuleData::FirestormDynamicGeometryInfoUpdate(d) => ModuleState::DynamicGeometry(
                crate::frame_updates::DynamicGeometry::new(&d.geometry),
            ),
            // SpawnBehavior.cpp: active, its slaves' times set on its
            // first update.
            // HijackerUpdate.cpp: no target, not in a vehicle and not
            // flagged for updating, every frame.
            ModuleData::HijackerUpdate(_) => ModuleState::Hijacker(Default::default()),
            // DynamicShroudClearingRangeUpdate.cpp: its constructor captures
            // `Object::getShroudClearingRange` as the object is made.
            ModuleData::DynamicShroudClearingRangeUpdate(d) => ModuleState::ShroudRange(Box::new(
                crate::shroud_range::ShroudRange::new_from_object(
                    d,
                    now,
                    refs.thing.shroud_clearing_range,
                    refs.thing.vision_range,
                    refs.geometry,
                    refs.status,
                    refs.player.is_some(),
                ),
            )),
            // QueueProductionExitUpdate.cpp: its initial burst to come,
            // and no wake frame.
            ModuleData::QueueProductionExitUpdate(d) => ModuleState::QueueExit {
                current_delay: 0,
                current_burst_count: d.initial_burst,
            },
            // BattlePlanUpdate.cpp: idle with no plan, and no wake frame.
            ModuleData::BattlePlanUpdate(_) => ModuleState::BattlePlan(Default::default()),
            // DemoTrapUpdate.cpp: its mode is set in onObjectCreated.
            ModuleData::DemoTrapUpdate(_) => ModuleState::DemoTrap(Default::default()),
            ModuleData::SpawnBehavior(d) => {
                ModuleState::Spawn(Box::new(crate::spawn::Spawn::new(d)))
            }
            // CountermeasuresBehavior.cpp: its volleys loaded, waking next
            // frame.
            ModuleData::CountermeasuresBehavior(d) => {
                wake(UPDATE_SLEEP_NONE);
                ModuleState::Countermeasures(Box::new(
                    crate::countermeasures::Countermeasures::new(d),
                ))
            }
            // AutoFindHealingUpdate.cpp: scans on its first update.
            ModuleData::AutoFindHealingUpdate(_) => ModuleState::AutoFindHealing {
                next_scan_frames: 0,
            },
            _ => ModuleState::Unported,
        };
        Ok(Self {
            kind: ModuleKind::Behavior(index),
            update,
            upgrade,
            state,
            rally_point: None,
        })
    }
}
