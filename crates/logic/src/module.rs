// Based on EA's ObjectHelper.h, FiringTracker.cpp, the helper and module
// sources named below, and UpgradeModule.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The modules an object is made with, as far as their constructors are
//! ported.
use crate::update::{Phase, UpdateSchedule, UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use iron_dunes_core::random::Random;
use iron_dunes_data::module::{ModuleData, MODULEINTERFACE_UPDATE};
use iron_dunes_data::thing::{GeometryInfo, ModuleNugget};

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
    /// A behavior module whose constructor is not ported yet: its
    /// schedule is only what `registerObject` gives a module that sets
    /// none.
    Unported,
    AutoHeal {
        soonest_heal_frame: u32,
        stopped: bool,
        /// The upgrade mux's `m_upgradeExecuted`.
        upgrade_executed: bool,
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
    EnemyNear {
        enemy_near: bool,
        enemy_scan_delay: u32,
    },
    Checkpoint {
        ally_near: bool,
        enemy_near: bool,
        enemy_scan_delay: u32,
        max_minor_radius: f32,
    },
}

/// One of an object's modules, in `m_behaviors` order.
#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    pub kind: ModuleKind,
    /// The schedule of an update module.
    pub update: Option<UpdateSchedule>,
    pub state: ModuleState,
}

/// Behavior modules derived from `AIUpdateInterface`, which update in
/// the initial phase.
const AI_UPDATE_MODULES: [&[u8]; 15] = [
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
    /// phase.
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
        Self {
            kind: ModuleKind::Helper(helper),
            update: Some(update),
            state: ModuleState::Helper,
        }
    }

    /// A behavior module's constructor, for the ported ones; the others
    /// are [`ModuleState::Unported`].
    pub(crate) fn behavior(
        index: usize,
        nugget: &ModuleNugget,
        data: &ModuleData,
        geometry: &GeometryInfo,
        now: u32,
        random: &mut Random,
    ) -> Self {
        let mut update =
            (nugget.interfaces & MODULEINTERFACE_UPDATE != 0).then(UpdateSchedule::default);
        let phase = behavior_update_phase(&nugget.name);
        let mut wake = |delay: u32| {
            if let Some(update) = update.as_mut() {
                update.set_wake_frame_unlisted(now, delay, phase);
            }
        };
        let state = match data {
            // AutoHealBehavior.cpp: an active one gives itself its upgrade
            // (waking next frame), then picks a random first heal.
            ModuleData::AutoHealBehavior(d) => {
                if d.initially_active {
                    wake(UPDATE_SLEEP_NONE);
                    wake(random.inclusive_i32(1, d.healing_delay as i32) as u32);
                } else {
                    wake(UPDATE_SLEEP_FOREVER);
                }
                ModuleState::AutoHeal {
                    soonest_heal_frame: 0,
                    stopped: false,
                    upgrade_executed: d.initially_active,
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
                max_minor_radius: geometry.minor_radius,
            },
            _ => ModuleState::Unported,
        };
        Self {
            kind: ModuleKind::Behavior(index),
            update,
            state,
        }
    }
}
