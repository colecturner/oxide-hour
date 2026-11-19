// Based on EA's Module.h, ModuleFactory.cpp, W3DModuleFactory.cpp, DieModule.cpp,
// UpgradeModule.h, AutoHealBehavior.h, StealthUpdate.cpp and .h and Eva.cpp;
// see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Object modules: the registry `ModuleFactory` builds, and the module data
//! read from each `Behavior`, `Body`, `Draw` and `ClientUpdate` block.
use crate::armor::{ArmorStore, DEATH_NAMES};
use crate::damage_fx::DamageFxStore;
use crate::fields::{
    parse_all_or_none_flags, parse_bit_flags, parse_bit_string32, parse_duration_unsigned_int,
    parse_velocity_real,
};
use crate::fx_list::FxListStore;
use crate::locomotor::LocomotorStore;
use crate::ocl::ObjectCreationListStore;
use crate::player_template::VETERANCY_NAMES;
use crate::science::ScienceStore;
use crate::special_power::SpecialPowerStore;
use crate::thing::KIND_OF_NAMES;
use crate::weapon::{WeaponStore, OBJECT_STATUS_NAMES};
use iron_dunes_core::name_key::{NameKey, NameKeyGenerator};
use iron_dunes_formats::ini::{scan_index_list, Ini, IniErrorKind, IniResult, SEPS};

/// Declares a module data class that extends `$base_ty`: its struct,
/// constructor values (the base's default, or the value in brackets) and
/// field function, which tries the base's tables first, as the class's
/// `buildFieldParse` adds them.
macro_rules! data_class {
    (
        $(#[$doc:meta])*
        $name:ident, $field_fn:ident: $base:ident: $base_ty:ty = $base_field:path {
            $($body:tt)*
        }
        $($rest:tt)*
    ) => {
        data_class! {
            $(#[$doc])*
            $name, $field_fn: $base: $base_ty [<$base_ty>::default()] = $base_field {
                $($body)*
            }
            $($rest)*
        }
    };
    (
        $(#[$doc:meta])*
        $name:ident, $field_fn:ident: $base:ident: $base_ty:ty [$base_default:expr] = $base_field:path {
            $($(#[$member_doc:meta])* $member:ident: $ty:ty = $default:expr,)*
        }
        |$ini:ident, $data:ident, $refs:ident| { $($field:literal => $parse:expr,)* }
    ) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq)]
        pub struct $name {
            pub $base: $base_ty,
            $($(#[$member_doc])* pub $member: $ty,)*
        }

        impl Default for $name {
            fn default() -> Self {
                Self {
                    $base: $base_default,
                    $($member: $default,)*
                }
            }
        }

        #[allow(unreachable_code)]
        pub(crate) fn $field_fn(
            $ini: &mut Ini<'_>,
            $data: &mut $name,
            $refs: &mut ModuleRefs<'_>,
            field: &[u8],
        ) -> IniResult<bool> {
            if $base_field($ini, &mut $data.$base, $refs, field)? {
                return Ok(true);
            }
            #[allow(clippy::unit_arg)]
            match field {
                $($field => $parse,)*
                _ => return Ok(false),
            }
            Ok(true)
        }
    };
}

mod ai;
mod behavior;
mod body;
mod collide;
mod contain;
mod create;
mod damage;
mod death;
mod dock;
mod draw;
mod physics;
mod power;
mod superweapon;
mod update;
mod upgrade;
pub use ai::*;
pub use behavior::*;
pub use body::*;
pub use collide::*;
pub use contain::*;
pub use create::*;
pub use damage::*;
pub use death::*;
pub use dock::*;
pub use draw::*;
pub use physics::*;
pub use power::*;
pub use superweapon::*;
pub use update::*;
pub use upgrade::*;

/// `ModuleType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleType {
    Behavior,
    Draw,
    ClientUpdate,
}

/// `MODULEINTERFACE_UPDATE` and the other `ModuleInterfaceType` bits.
pub const MODULEINTERFACE_UPDATE: u32 = 0x0001;
pub const MODULEINTERFACE_DIE: u32 = 0x0002;
pub const MODULEINTERFACE_DAMAGE: u32 = 0x0004;
pub const MODULEINTERFACE_CREATE: u32 = 0x0008;
pub const MODULEINTERFACE_COLLIDE: u32 = 0x0010;
pub const MODULEINTERFACE_BODY: u32 = 0x0020;
pub const MODULEINTERFACE_CONTAIN: u32 = 0x0040;
pub const MODULEINTERFACE_UPGRADE: u32 = 0x0080;
pub const MODULEINTERFACE_SPECIAL_POWER: u32 = 0x0100;
pub const MODULEINTERFACE_DESTROY: u32 = 0x0200;
pub const MODULEINTERFACE_DRAW: u32 = 0x0400;
pub const MODULEINTERFACE_CLIENT_UPDATE: u32 = 0x0800;

/// One `addModule` registration: the class name, its `getModuleType`, its
/// `getInterfaceMask` and the module data class its `friend_newModuleData`
/// reads (`ModuleData` itself, with no fields, when no class in its chain
/// declares one).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleTemplate {
    pub name: &'static str,
    pub module_type: ModuleType,
    pub interfaces: u32,
    pub data: &'static str,
}

/// Every module `W3DModuleFactory::init` registers, `ModuleFactory::init`'s
/// first, in order, without the `ALLOW_SURRENDER` and `ALLOW_DEMORALIZE`
/// modules neither tree defines. Both trees register the same modules;
/// `WeaponBonusUpgrade` is registered twice, the second replacing the first.
#[rustfmt::skip]
pub const MODULES: &[ModuleTemplate] = &[
    ModuleTemplate { name: "AutoHealBehavior", module_type: ModuleType::Behavior, interfaces: 0x0085, data: "AutoHealBehaviorModuleData" },
    ModuleTemplate { name: "GrantStealthBehavior", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "GrantStealthBehaviorModuleData" },
    ModuleTemplate { name: "NeutronBlastBehavior", module_type: ModuleType::Behavior, interfaces: 0x0003, data: "NeutronBlastBehaviorModuleData" },
    ModuleTemplate { name: "BridgeBehavior", module_type: ModuleType::Behavior, interfaces: 0x0007, data: "BridgeBehaviorModuleData" },
    ModuleTemplate { name: "BridgeScaffoldBehavior", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "UpdateModuleData" },
    ModuleTemplate { name: "BridgeTowerBehavior", module_type: ModuleType::Behavior, interfaces: 0x0006, data: "ModuleData" },
    ModuleTemplate { name: "CountermeasuresBehavior", module_type: ModuleType::Behavior, interfaces: 0x0081, data: "CountermeasuresBehaviorModuleData" },
    ModuleTemplate { name: "DumbProjectileBehavior", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "DumbProjectileBehaviorModuleData" },
    ModuleTemplate { name: "PhysicsBehavior", module_type: ModuleType::Behavior, interfaces: 0x0011, data: "PhysicsBehaviorModuleData" },
    ModuleTemplate { name: "InstantDeathBehavior", module_type: ModuleType::Behavior, interfaces: 0x0002, data: "InstantDeathBehaviorModuleData" },
    ModuleTemplate { name: "SlowDeathBehavior", module_type: ModuleType::Behavior, interfaces: 0x0003, data: "SlowDeathBehaviorModuleData" },
    ModuleTemplate { name: "HelicopterSlowDeathBehavior", module_type: ModuleType::Behavior, interfaces: 0x0003, data: "HelicopterSlowDeathBehaviorModuleData" },
    ModuleTemplate { name: "NeutronMissileSlowDeathBehavior", module_type: ModuleType::Behavior, interfaces: 0x0003, data: "NeutronMissileSlowDeathBehaviorModuleData" },
    ModuleTemplate { name: "CaveContain", module_type: ModuleType::Behavior, interfaces: 0x005f, data: "CaveContainModuleData" },
    ModuleTemplate { name: "OpenContain", module_type: ModuleType::Behavior, interfaces: 0x0057, data: "OpenContainModuleData" },
    ModuleTemplate { name: "OverchargeBehavior", module_type: ModuleType::Behavior, interfaces: 0x0005, data: "OverchargeBehaviorModuleData" },
    ModuleTemplate { name: "HealContain", module_type: ModuleType::Behavior, interfaces: 0x0057, data: "HealContainModuleData" },
    ModuleTemplate { name: "GarrisonContain", module_type: ModuleType::Behavior, interfaces: 0x0057, data: "GarrisonContainModuleData" },
    ModuleTemplate { name: "InternetHackContain", module_type: ModuleType::Behavior, interfaces: 0x0057, data: "InternetHackContainModuleData" },
    ModuleTemplate { name: "TransportContain", module_type: ModuleType::Behavior, interfaces: 0x0057, data: "TransportContainModuleData" },
    ModuleTemplate { name: "RiderChangeContain", module_type: ModuleType::Behavior, interfaces: 0x0057, data: "RiderChangeContainModuleData" },
    ModuleTemplate { name: "RailedTransportContain", module_type: ModuleType::Behavior, interfaces: 0x0057, data: "TransportContainModuleData" },
    ModuleTemplate { name: "MobNexusContain", module_type: ModuleType::Behavior, interfaces: 0x0057, data: "MobNexusContainModuleData" },
    ModuleTemplate { name: "TunnelContain", module_type: ModuleType::Behavior, interfaces: 0x005f, data: "TunnelContainModuleData" },
    ModuleTemplate { name: "OverlordContain", module_type: ModuleType::Behavior, interfaces: 0x0057, data: "OverlordContainModuleData" },
    ModuleTemplate { name: "HelixContain", module_type: ModuleType::Behavior, interfaces: 0x0057, data: "HelixContainModuleData" },
    ModuleTemplate { name: "ParachuteContain", module_type: ModuleType::Behavior, interfaces: 0x0057, data: "ParachuteContainModuleData" },
    ModuleTemplate { name: "PropagandaTowerBehavior", module_type: ModuleType::Behavior, interfaces: 0x0003, data: "PropagandaTowerBehaviorModuleData" },
    ModuleTemplate { name: "BunkerBusterBehavior", module_type: ModuleType::Behavior, interfaces: 0x0003, data: "BunkerBusterBehaviorModuleData" },
    ModuleTemplate { name: "FireWeaponWhenDamagedBehavior", module_type: ModuleType::Behavior, interfaces: 0x0085, data: "FireWeaponWhenDamagedBehaviorModuleData" },
    ModuleTemplate { name: "FireWeaponWhenDeadBehavior", module_type: ModuleType::Behavior, interfaces: 0x0082, data: "FireWeaponWhenDeadBehaviorModuleData" },
    ModuleTemplate { name: "GenerateMinefieldBehavior", module_type: ModuleType::Behavior, interfaces: 0x0083, data: "GenerateMinefieldBehaviorModuleData" },
    ModuleTemplate { name: "ParkingPlaceBehavior", module_type: ModuleType::Behavior, interfaces: 0x0003, data: "ParkingPlaceBehaviorModuleData" },
    ModuleTemplate { name: "FlightDeckBehavior", module_type: ModuleType::Behavior, interfaces: 0x0003, data: "FlightDeckBehaviorModuleData" },
    ModuleTemplate { name: "PoisonedBehavior", module_type: ModuleType::Behavior, interfaces: 0x0005, data: "PoisonedBehaviorModuleData" },
    ModuleTemplate { name: "RebuildHoleBehavior", module_type: ModuleType::Behavior, interfaces: 0x0003, data: "RebuildHoleBehaviorModuleData" },
    ModuleTemplate { name: "SupplyWarehouseCripplingBehavior", module_type: ModuleType::Behavior, interfaces: 0x0005, data: "SupplyWarehouseCripplingBehaviorModuleData" },
    ModuleTemplate { name: "TechBuildingBehavior", module_type: ModuleType::Behavior, interfaces: 0x0003, data: "TechBuildingBehaviorModuleData" },
    ModuleTemplate { name: "MinefieldBehavior", module_type: ModuleType::Behavior, interfaces: 0x0017, data: "MinefieldBehaviorModuleData" },
    ModuleTemplate { name: "BattleBusSlowDeathBehavior", module_type: ModuleType::Behavior, interfaces: 0x0003, data: "BattleBusSlowDeathBehaviorModuleData" },
    ModuleTemplate { name: "JetSlowDeathBehavior", module_type: ModuleType::Behavior, interfaces: 0x0003, data: "JetSlowDeathBehaviorModuleData" },
    ModuleTemplate { name: "RailroadBehavior", module_type: ModuleType::Behavior, interfaces: 0x0011, data: "RailroadBehaviorModuleData" },
    ModuleTemplate { name: "SpawnBehavior", module_type: ModuleType::Behavior, interfaces: 0x0007, data: "SpawnBehaviorModuleData" },
    ModuleTemplate { name: "DestroyDie", module_type: ModuleType::Behavior, interfaces: 0x0002, data: "DieModuleData" },
    ModuleTemplate { name: "FXListDie", module_type: ModuleType::Behavior, interfaces: 0x0082, data: "FXListDieModuleData" },
    ModuleTemplate { name: "CrushDie", module_type: ModuleType::Behavior, interfaces: 0x0002, data: "CrushDieModuleData" },
    ModuleTemplate { name: "DamDie", module_type: ModuleType::Behavior, interfaces: 0x0002, data: "DamDieModuleData" },
    ModuleTemplate { name: "CreateCrateDie", module_type: ModuleType::Behavior, interfaces: 0x0002, data: "CreateCrateDieModuleData" },
    ModuleTemplate { name: "CreateObjectDie", module_type: ModuleType::Behavior, interfaces: 0x0002, data: "CreateObjectDieModuleData" },
    ModuleTemplate { name: "EjectPilotDie", module_type: ModuleType::Behavior, interfaces: 0x0002, data: "EjectPilotDieModuleData" },
    ModuleTemplate { name: "SpecialPowerCompletionDie", module_type: ModuleType::Behavior, interfaces: 0x0002, data: "SpecialPowerCompletionDieModuleData" },
    ModuleTemplate { name: "RebuildHoleExposeDie", module_type: ModuleType::Behavior, interfaces: 0x0002, data: "RebuildHoleExposeDieModuleData" },
    ModuleTemplate { name: "UpgradeDie", module_type: ModuleType::Behavior, interfaces: 0x0002, data: "UpgradeDieModuleData" },
    ModuleTemplate { name: "KeepObjectDie", module_type: ModuleType::Behavior, interfaces: 0x0002, data: "DieModuleData" },
    ModuleTemplate { name: "AssistedTargetingUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "AssistedTargetingUpdateModuleData" },
    ModuleTemplate { name: "AutoFindHealingUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "AutoFindHealingUpdateModuleData" },
    ModuleTemplate { name: "BaseRegenerateUpdate", module_type: ModuleType::Behavior, interfaces: 0x0005, data: "BaseRegenerateUpdateModuleData" },
    ModuleTemplate { name: "StealthDetectorUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "StealthDetectorUpdateModuleData" },
    ModuleTemplate { name: "StealthUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "StealthUpdateModuleData" },
    ModuleTemplate { name: "DeletionUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "DeletionUpdateModuleData" },
    ModuleTemplate { name: "SmartBombTargetHomingUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "SmartBombTargetHomingUpdateModuleData" },
    ModuleTemplate { name: "DynamicShroudClearingRangeUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "DynamicShroudClearingRangeUpdateModuleData" },
    ModuleTemplate { name: "DeployStyleAIUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "DeployStyleAIUpdateModuleData" },
    ModuleTemplate { name: "AssaultTransportAIUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "AssaultTransportAIUpdateModuleData" },
    ModuleTemplate { name: "HordeUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "HordeUpdateModuleData" },
    ModuleTemplate { name: "ToppleUpdate", module_type: ModuleType::Behavior, interfaces: 0x0011, data: "ToppleUpdateModuleData" },
    ModuleTemplate { name: "EnemyNearUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "EnemyNearUpdateModuleData" },
    ModuleTemplate { name: "LifetimeUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "LifetimeUpdateModuleData" },
    ModuleTemplate { name: "RadiusDecalUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "RadiusDecalUpdateModuleData" },
    ModuleTemplate { name: "EMPUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "EMPUpdateModuleData" },
    ModuleTemplate { name: "LeafletDropBehavior", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "LeafletDropBehaviorModuleData" },
    ModuleTemplate { name: "AutoDepositUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "AutoDepositUpdateModuleData" },
    ModuleTemplate { name: "WeaponBonusUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "WeaponBonusUpdateModuleData" },
    ModuleTemplate { name: "MissileAIUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "MissileAIUpdateModuleData" },
    ModuleTemplate { name: "NeutronMissileUpdate", module_type: ModuleType::Behavior, interfaces: 0x0003, data: "NeutronMissileUpdateModuleData" },
    ModuleTemplate { name: "FireSpreadUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "FireSpreadUpdateModuleData" },
    ModuleTemplate { name: "FireWeaponUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "FireWeaponUpdateModuleData" },
    ModuleTemplate { name: "FlammableUpdate", module_type: ModuleType::Behavior, interfaces: 0x0005, data: "FlammableUpdateModuleData" },
    ModuleTemplate { name: "FloatUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "FloatUpdateModuleData" },
    ModuleTemplate { name: "TensileFormationUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "TensileFormationUpdateModuleData" },
    ModuleTemplate { name: "HeightDieUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "HeightDieUpdateModuleData" },
    ModuleTemplate { name: "ChinookAIUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "ChinookAIUpdateModuleData" },
    ModuleTemplate { name: "JetAIUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "JetAIUpdateModuleData" },
    ModuleTemplate { name: "AIUpdateInterface", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "AIUpdateModuleData" },
    ModuleTemplate { name: "SupplyTruckAIUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "SupplyTruckAIUpdateModuleData" },
    ModuleTemplate { name: "DeliverPayloadAIUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "DeliverPayloadAIUpdateModuleData" },
    ModuleTemplate { name: "HackInternetAIUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "HackInternetAIUpdateModuleData" },
    ModuleTemplate { name: "DynamicGeometryInfoUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "DynamicGeometryInfoUpdateModuleData" },
    ModuleTemplate { name: "FirestormDynamicGeometryInfoUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "FirestormDynamicGeometryInfoUpdateModuleData" },
    ModuleTemplate { name: "LaserUpdate", module_type: ModuleType::ClientUpdate, interfaces: 0x0800, data: "LaserUpdateModuleData" },
    ModuleTemplate { name: "PointDefenseLaserUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "PointDefenseLaserUpdateModuleData" },
    ModuleTemplate { name: "CleanupHazardUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "CleanupHazardUpdateModuleData" },
    ModuleTemplate { name: "CommandButtonHuntUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "CommandButtonHuntUpdateModuleData" },
    ModuleTemplate { name: "PilotFindVehicleUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "PilotFindVehicleUpdateModuleData" },
    ModuleTemplate { name: "DemoTrapUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "DemoTrapUpdateModuleData" },
    ModuleTemplate { name: "ParticleUplinkCannonUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "ParticleUplinkCannonUpdateModuleData" },
    ModuleTemplate { name: "SpectreGunshipUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "SpectreGunshipUpdateModuleData" },
    ModuleTemplate { name: "SpectreGunshipDeploymentUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "SpectreGunshipDeploymentUpdateModuleData" },
    ModuleTemplate { name: "BaikonurLaunchPower", module_type: ModuleType::Behavior, interfaces: 0x0100, data: "BaikonurLaunchPowerModuleData" },
    ModuleTemplate { name: "BattlePlanUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "BattlePlanUpdateModuleData" },
    ModuleTemplate { name: "ProjectileStreamUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "UpdateModuleData" },
    ModuleTemplate { name: "QueueProductionExitUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "QueueProductionExitUpdateModuleData" },
    ModuleTemplate { name: "RepairDockUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "RepairDockUpdateModuleData" },
    ModuleTemplate { name: "RailedTransportDockUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "RailedTransportDockUpdateModuleData" },
    ModuleTemplate { name: "DefaultProductionExitUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "DefaultProductionExitUpdateModuleData" },
    ModuleTemplate { name: "SpawnPointProductionExitUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "SpawnPointProductionExitUpdateModuleData" },
    ModuleTemplate { name: "SpyVisionUpdate", module_type: ModuleType::Behavior, interfaces: 0x0081, data: "SpyVisionUpdateModuleData" },
    ModuleTemplate { name: "SlavedUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "SlavedUpdateModuleData" },
    ModuleTemplate { name: "MobMemberSlavedUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "MobMemberSlavedUpdateModuleData" },
    ModuleTemplate { name: "OCLUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "OCLUpdateModuleData" },
    ModuleTemplate { name: "SpecialAbilityUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "SpecialAbilityUpdateModuleData" },
    ModuleTemplate { name: "MissileLauncherBuildingUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "MissileLauncherBuildingUpdateModuleData" },
    ModuleTemplate { name: "SupplyCenterProductionExitUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "SupplyCenterProductionExitUpdateModuleData" },
    ModuleTemplate { name: "SupplyCenterDockUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "SupplyCenterDockUpdateModuleData" },
    ModuleTemplate { name: "SupplyWarehouseDockUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "SupplyWarehouseDockUpdateModuleData" },
    ModuleTemplate { name: "DozerAIUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "DozerAIUpdateModuleData" },
    ModuleTemplate { name: "RailedTransportAIUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "RailedTransportAIUpdateModuleData" },
    ModuleTemplate { name: "ProductionUpdate", module_type: ModuleType::Behavior, interfaces: 0x0003, data: "ProductionUpdateModuleData" },
    ModuleTemplate { name: "ProneUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "ProneUpdateModuleData" },
    ModuleTemplate { name: "StickyBombUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "StickyBombUpdateModuleData" },
    ModuleTemplate { name: "FireOCLAfterWeaponCooldownUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "FireOCLAfterWeaponCooldownUpdateModuleData" },
    ModuleTemplate { name: "HijackerUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "HijackerUpdateModuleData" },
    ModuleTemplate { name: "StructureToppleUpdate", module_type: ModuleType::Behavior, interfaces: 0x0003, data: "StructureToppleUpdateModuleData" },
    ModuleTemplate { name: "StructureCollapseUpdate", module_type: ModuleType::Behavior, interfaces: 0x0003, data: "StructureCollapseUpdateModuleData" },
    ModuleTemplate { name: "BoneFXUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "BoneFXUpdateModuleData" },
    ModuleTemplate { name: "RadarUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "RadarUpdateModuleData" },
    ModuleTemplate { name: "AnimationSteeringUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "AnimationSteeringUpdateModuleData" },
    ModuleTemplate { name: "TransportAIUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "AIUpdateModuleData" },
    ModuleTemplate { name: "WanderAIUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "AIUpdateModuleData" },
    ModuleTemplate { name: "WaveGuideUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "WaveGuideUpdateModuleData" },
    ModuleTemplate { name: "WorkerAIUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "WorkerAIUpdateModuleData" },
    ModuleTemplate { name: "PowerPlantUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "PowerPlantUpdateModuleData" },
    ModuleTemplate { name: "CheckpointUpdate", module_type: ModuleType::Behavior, interfaces: 0x0001, data: "CheckpointUpdateModuleData" },
    ModuleTemplate { name: "CostModifierUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "CostModifierUpgradeModuleData" },
    ModuleTemplate { name: "ActiveShroudUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "ActiveShroudUpgradeModuleData" },
    ModuleTemplate { name: "ArmorUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "UpgradeModuleData" },
    ModuleTemplate { name: "CommandSetUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "CommandSetUpgradeModuleData" },
    ModuleTemplate { name: "GrantScienceUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "GrantScienceUpgradeModuleData" },
    ModuleTemplate { name: "PassengersFireUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "UpgradeModuleData" },
    ModuleTemplate { name: "StatusBitsUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "StatusBitsUpgradeModuleData" },
    ModuleTemplate { name: "SubObjectsUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "SubObjectsUpgradeModuleData" },
    ModuleTemplate { name: "StealthUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "UpgradeModuleData" },
    ModuleTemplate { name: "RadarUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "RadarUpgradeModuleData" },
    ModuleTemplate { name: "PowerPlantUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "UpgradeModuleData" },
    ModuleTemplate { name: "LocomotorSetUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "UpgradeModuleData" },
    ModuleTemplate { name: "ObjectCreationUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "ObjectCreationUpgradeModuleData" },
    ModuleTemplate { name: "ReplaceObjectUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "ReplaceObjectUpgradeModuleData" },
    ModuleTemplate { name: "ModelConditionUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "ModelConditionUpgradeModuleData" },
    ModuleTemplate { name: "UnpauseSpecialPowerUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "UnpauseSpecialPowerUpgradeModuleData" },
    ModuleTemplate { name: "WeaponBonusUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "UpgradeModuleData" },
    ModuleTemplate { name: "WeaponSetUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "UpgradeModuleData" },
    ModuleTemplate { name: "WeaponBonusUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "UpgradeModuleData" },
    ModuleTemplate { name: "ExperienceScalarUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "ExperienceScalarUpgradeModuleData" },
    ModuleTemplate { name: "MaxHealthUpgrade", module_type: ModuleType::Behavior, interfaces: 0x0080, data: "MaxHealthUpgradeModuleData" },
    ModuleTemplate { name: "LockWeaponCreate", module_type: ModuleType::Behavior, interfaces: 0x0008, data: "LockWeaponCreateModuleData" },
    ModuleTemplate { name: "PreorderCreate", module_type: ModuleType::Behavior, interfaces: 0x0008, data: "ModuleData" },
    ModuleTemplate { name: "SupplyCenterCreate", module_type: ModuleType::Behavior, interfaces: 0x0008, data: "ModuleData" },
    ModuleTemplate { name: "SupplyWarehouseCreate", module_type: ModuleType::Behavior, interfaces: 0x0008, data: "ModuleData" },
    ModuleTemplate { name: "SpecialPowerCreate", module_type: ModuleType::Behavior, interfaces: 0x0008, data: "ModuleData" },
    ModuleTemplate { name: "GrantUpgradeCreate", module_type: ModuleType::Behavior, interfaces: 0x0008, data: "GrantUpgradeCreateModuleData" },
    ModuleTemplate { name: "VeterancyGainCreate", module_type: ModuleType::Behavior, interfaces: 0x0008, data: "VeterancyGainCreateModuleData" },
    ModuleTemplate { name: "BoneFXDamage", module_type: ModuleType::Behavior, interfaces: 0x0004, data: "DamageModuleData" },
    ModuleTemplate { name: "TransitionDamageFX", module_type: ModuleType::Behavior, interfaces: 0x0004, data: "TransitionDamageFXModuleData" },
    ModuleTemplate { name: "FireWeaponCollide", module_type: ModuleType::Behavior, interfaces: 0x0010, data: "FireWeaponCollideModuleData" },
    ModuleTemplate { name: "SquishCollide", module_type: ModuleType::Behavior, interfaces: 0x0010, data: "CollideModuleData" },
    ModuleTemplate { name: "HealCrateCollide", module_type: ModuleType::Behavior, interfaces: 0x0010, data: "CrateCollideModuleData" },
    ModuleTemplate { name: "MoneyCrateCollide", module_type: ModuleType::Behavior, interfaces: 0x0010, data: "MoneyCrateCollideModuleData" },
    ModuleTemplate { name: "ShroudCrateCollide", module_type: ModuleType::Behavior, interfaces: 0x0010, data: "CrateCollideModuleData" },
    ModuleTemplate { name: "UnitCrateCollide", module_type: ModuleType::Behavior, interfaces: 0x0010, data: "UnitCrateCollideModuleData" },
    ModuleTemplate { name: "VeterancyCrateCollide", module_type: ModuleType::Behavior, interfaces: 0x0010, data: "VeterancyCrateCollideModuleData" },
    ModuleTemplate { name: "ConvertToCarBombCrateCollide", module_type: ModuleType::Behavior, interfaces: 0x0010, data: "ConvertToCarBombCrateCollideModuleData" },
    ModuleTemplate { name: "ConvertToHijackedVehicleCrateCollide", module_type: ModuleType::Behavior, interfaces: 0x0010, data: "ConvertToHijackedVehicleCrateCollideModuleData" },
    ModuleTemplate { name: "SabotageCommandCenterCrateCollide", module_type: ModuleType::Behavior, interfaces: 0x0010, data: "SabotageCommandCenterCrateCollideModuleData" },
    ModuleTemplate { name: "SabotageFakeBuildingCrateCollide", module_type: ModuleType::Behavior, interfaces: 0x0010, data: "SabotageFakeBuildingCrateCollideModuleData" },
    ModuleTemplate { name: "SabotageInternetCenterCrateCollide", module_type: ModuleType::Behavior, interfaces: 0x0010, data: "SabotageInternetCenterCrateCollideModuleData" },
    ModuleTemplate { name: "SabotageMilitaryFactoryCrateCollide", module_type: ModuleType::Behavior, interfaces: 0x0010, data: "SabotageMilitaryFactoryCrateCollideModuleData" },
    ModuleTemplate { name: "SabotagePowerPlantCrateCollide", module_type: ModuleType::Behavior, interfaces: 0x0010, data: "SabotagePowerPlantCrateCollideModuleData" },
    ModuleTemplate { name: "SabotageSuperweaponCrateCollide", module_type: ModuleType::Behavior, interfaces: 0x0010, data: "SabotageSuperweaponCrateCollideModuleData" },
    ModuleTemplate { name: "SabotageSupplyCenterCrateCollide", module_type: ModuleType::Behavior, interfaces: 0x0010, data: "SabotageSupplyCenterCrateCollideModuleData" },
    ModuleTemplate { name: "SabotageSupplyDropzoneCrateCollide", module_type: ModuleType::Behavior, interfaces: 0x0010, data: "SabotageSupplyDropzoneCrateCollideModuleData" },
    ModuleTemplate { name: "SalvageCrateCollide", module_type: ModuleType::Behavior, interfaces: 0x0010, data: "SalvageCrateCollideModuleData" },
    ModuleTemplate { name: "InactiveBody", module_type: ModuleType::Behavior, interfaces: 0x0020, data: "ModuleData" },
    ModuleTemplate { name: "ActiveBody", module_type: ModuleType::Behavior, interfaces: 0x0020, data: "ActiveBodyModuleData" },
    ModuleTemplate { name: "HighlanderBody", module_type: ModuleType::Behavior, interfaces: 0x0020, data: "ActiveBodyModuleData" },
    ModuleTemplate { name: "ImmortalBody", module_type: ModuleType::Behavior, interfaces: 0x0020, data: "ActiveBodyModuleData" },
    ModuleTemplate { name: "StructureBody", module_type: ModuleType::Behavior, interfaces: 0x0020, data: "StructureBodyModuleData" },
    ModuleTemplate { name: "HiveStructureBody", module_type: ModuleType::Behavior, interfaces: 0x0020, data: "HiveStructureBodyModuleData" },
    ModuleTemplate { name: "UndeadBody", module_type: ModuleType::Behavior, interfaces: 0x0020, data: "UndeadBodyModuleData" },
    ModuleTemplate { name: "CashHackSpecialPower", module_type: ModuleType::Behavior, interfaces: 0x0100, data: "CashHackSpecialPowerModuleData" },
    ModuleTemplate { name: "DefectorSpecialPower", module_type: ModuleType::Behavior, interfaces: 0x0100, data: "DefectorSpecialPowerModuleData" },
    ModuleTemplate { name: "OCLSpecialPower", module_type: ModuleType::Behavior, interfaces: 0x0100, data: "OCLSpecialPowerModuleData" },
    ModuleTemplate { name: "FireWeaponPower", module_type: ModuleType::Behavior, interfaces: 0x0100, data: "FireWeaponPowerModuleData" },
    ModuleTemplate { name: "SpecialAbility", module_type: ModuleType::Behavior, interfaces: 0x0100, data: "SpecialAbilityModuleData" },
    ModuleTemplate { name: "SpyVisionSpecialPower", module_type: ModuleType::Behavior, interfaces: 0x0100, data: "SpyVisionSpecialPowerModuleData" },
    ModuleTemplate { name: "CashBountyPower", module_type: ModuleType::Behavior, interfaces: 0x0100, data: "CashBountyPowerModuleData" },
    ModuleTemplate { name: "CleanupAreaPower", module_type: ModuleType::Behavior, interfaces: 0x0100, data: "CleanupAreaPowerModuleData" },
    ModuleTemplate { name: "AnimatedParticleSysBoneClientUpdate", module_type: ModuleType::ClientUpdate, interfaces: 0x0800, data: "ModuleData" },
    ModuleTemplate { name: "SwayClientUpdate", module_type: ModuleType::ClientUpdate, interfaces: 0x0800, data: "ModuleData" },
    ModuleTemplate { name: "BeaconClientUpdate", module_type: ModuleType::ClientUpdate, interfaces: 0x0800, data: "BeaconClientUpdateModuleData" },
    ModuleTemplate { name: "W3DDefaultDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "ModuleData" },
    ModuleTemplate { name: "W3DDebrisDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "ModuleData" },
    ModuleTemplate { name: "W3DModelDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "W3DModelDrawModuleData" },
    ModuleTemplate { name: "W3DLaserDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "W3DLaserDrawModuleData" },
    ModuleTemplate { name: "W3DOverlordTankDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "W3DOverlordTankDrawModuleData" },
    ModuleTemplate { name: "W3DOverlordTruckDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "W3DOverlordTruckDrawModuleData" },
    ModuleTemplate { name: "W3DOverlordAircraftDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "W3DOverlordAircraftDrawModuleData" },
    ModuleTemplate { name: "W3DProjectileStreamDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "W3DProjectileStreamDrawModuleData" },
    ModuleTemplate { name: "W3DPoliceCarDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "W3DTruckDrawModuleData" },
    ModuleTemplate { name: "W3DRopeDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "ModuleData" },
    ModuleTemplate { name: "W3DScienceModelDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "W3DScienceModelDrawModuleData" },
    ModuleTemplate { name: "W3DSupplyDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "W3DSupplyDrawModuleData" },
    ModuleTemplate { name: "W3DDependencyModelDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "W3DDependencyModelDrawModuleData" },
    ModuleTemplate { name: "W3DTankDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "W3DTankDrawModuleData" },
    ModuleTemplate { name: "W3DTruckDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "W3DTruckDrawModuleData" },
    ModuleTemplate { name: "W3DTracerDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "ModuleData" },
    ModuleTemplate { name: "W3DTankTruckDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "W3DTankTruckDrawModuleData" },
    ModuleTemplate { name: "W3DTreeDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "W3DTreeDrawModuleData" },
    ModuleTemplate { name: "W3DPropDraw", module_type: ModuleType::Draw, interfaces: 0x0400, data: "W3DPropDrawModuleData" },
];
/// `ModuleFactory::findModuleTemplate`: the name matches case-sensitively.
/// The original looks it up by the name key of the type digit and the name,
/// all of which `ModuleFactory::init` already keyed, so known names key
/// nothing here; an unknown name is keyed and then crashes the original.
pub fn find_module(name: &[u8], module_type: ModuleType) -> Option<&'static ModuleTemplate> {
    MODULES
        .iter()
        .rev()
        .find(|module| module.module_type == module_type && module.name.as_bytes() == name)
}

/// The stores module data fields look names up in.
pub struct ModuleRefs<'s> {
    pub fx_lists: &'s FxListStore,
    pub weapons: &'s WeaponStore,
    pub ocls: &'s ObjectCreationListStore,
    pub special_powers: &'s SpecialPowerStore,
    pub armor: &'s ArmorStore,
    pub damage_fxs: &'s DamageFxStore,
    pub locomotors: &'s LocomotorStore,
    pub sciences: &'s ScienceStore,
    pub name_keys: &'s mut NameKeyGenerator,
}

impl ModuleRefs<'_> {
    /// `INI::parseFXList`.
    pub fn fx_list(&mut self, ini: &mut Ini<'_>) -> IniResult<Option<NameKey>> {
        let name = ini.token(SEPS)?;
        Ok(self.fx_lists.find(name, self.name_keys))
    }

    /// `INI::parseObjectCreationList`.
    pub fn ocl(&mut self, ini: &mut Ini<'_>) -> IniResult<Option<NameKey>> {
        let name = ini.token(SEPS)?;
        Ok(self.ocls.find(name, self.name_keys))
    }

    /// `INI::parseWeaponTemplate`: a weapon name key, or `None` when not
    /// found (or `None`).
    pub fn weapon(&mut self, ini: &mut Ini<'_>) -> IniResult<Option<NameKey>> {
        let name = ini.token(SEPS)?;
        Ok(self.weapons.find(name, self.name_keys))
    }

    /// `INI::parseSpecialPowerTemplate`: looked up by exact name, keeping
    /// the name; a name not found is nothing.
    pub fn special_power(&mut self, ini: &mut Ini<'_>) -> IniResult<Option<Vec<u8>>> {
        let name = ini.token(SEPS)?;
        Ok(self
            .special_powers
            .find(name)
            .map(|power| power.name.clone()))
    }
}

/// `DieMuxData`.
#[derive(Debug, Clone, PartialEq)]
pub struct DieMuxData {
    /// Bits indexed by [`DEATH_NAMES`]; every bit by default.
    pub death_types: u32,
    /// Bits indexed by [`VETERANCY_NAMES`]; every bit by default.
    pub veterancy_levels: u32,
    /// Bits indexed by [`OBJECT_STATUS_NAMES`].
    pub exempt_status: u128,
    pub required_status: u128,
}

impl Default for DieMuxData {
    fn default() -> Self {
        Self {
            death_types: u32::MAX,
            veterancy_levels: u32::MAX,
            exempt_status: 0,
            required_status: 0,
        }
    }
}

/// `DieModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DieModuleData {
    pub die_mux: DieMuxData,
}

/// `UpgradeMuxData`. Upgrade names are kept: `Upgrade.ini` loads after the
/// objects.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UpgradeMuxData {
    /// `TriggeredBy`.
    pub activation_upgrade_names: Vec<Vec<u8>>,
    pub conflicting_upgrade_names: Vec<Vec<u8>>,
    pub removal_upgrade_names: Vec<Vec<u8>>,
    pub fx_list_upgrade: Option<NameKey>,
    pub requires_all_triggers: bool,
}

/// `AutoHealBehaviorModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoHealBehaviorModuleData {
    pub upgrade_mux: UpgradeMuxData,
    pub initially_active: bool,
    pub single_burst: bool,
    pub healing_amount: i32,
    /// Frames.
    pub healing_delay: u32,
    pub start_healing_delay: u32,
    pub radius: f32,
    pub affects_whole_player: bool,
    pub skip_self_for_healing: bool,
    /// Bits indexed by [`KIND_OF_NAMES`]; every bit by default.
    pub kind_of: u128,
    pub forbidden_kind_of: u128,
    /// Particle system names, kept as written.
    pub radius_particle_system: Vec<u8>,
    pub unit_heal_pulse_particle_system: Vec<u8>,
}

/// Every `KindOf` bit set (`SET_ALL_KINDOFMASK_BITS`).
pub const ALL_KIND_OF: u128 = (1 << KIND_OF_NAMES.len()) - 1;

impl Default for AutoHealBehaviorModuleData {
    fn default() -> Self {
        Self {
            upgrade_mux: UpgradeMuxData::default(),
            initially_active: false,
            single_burst: false,
            healing_amount: 0,
            healing_delay: u32::MAX,
            start_healing_delay: 0,
            radius: 0.0,
            affects_whole_player: false,
            skip_self_for_healing: false,
            kind_of: ALL_KIND_OF,
            forbidden_kind_of: 0,
            radius_particle_system: Vec::new(),
            unit_heal_pulse_particle_system: Vec::new(),
        }
    }
}

/// `TheEvaMessageNames`, without its `EVA_INVALID` end marker.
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

/// `TheStealthLevelNames`.
pub const STEALTH_LEVEL_NAMES: [&str; 9] = [
    "ATTACKING",
    "MOVING",
    "USING_ABILITY",
    "FIRING_PRIMARY",
    "FIRING_SECONDARY",
    "FIRING_TERTIARY",
    "NO_BLACK_MARKET",
    "TAKING_DAMAGE",
    "RIDERS_ATTACKING",
];
/// `StealthUpdateModuleData`. Fields the constructor leaves unset start at
/// zero: module data comes from the original's zeroing `operator new`.
#[derive(Debug, Clone, PartialEq)]
pub struct StealthUpdateModuleData {
    /// Bits indexed by [`OBJECT_STATUS_NAMES`].
    pub hint_detectable_states: u128,
    pub required_status: u128,
    pub forbidden_status: u128,
    pub disguise_reveal_fx: Option<NameKey>,
    pub disguise_fx: Option<NameKey>,
    /// Per frame.
    pub stealth_speed: f32,
    pub friendly_opacity_min: f32,
    pub friendly_opacity_max: f32,
    pub reveal_distance_from_target: f32,
    pub disguise_transition_frames: u32,
    pub disguise_reveal_transition_frames: u32,
    pub pulse_frames: u32,
    pub stealth_delay: u32,
    /// Bits indexed by [`STEALTH_LEVEL_NAMES`].
    pub stealth_level: u32,
    pub black_market_check_frames: u32,
    /// Indexes into [`EVA_MESSAGE_NAMES`]; `None` is `EVA_Invalid`.
    pub enemy_detection_eva_event: Option<usize>,
    pub own_detection_eva_event: Option<usize>,
    pub innate_stealth: bool,
    pub order_idle_enemies_to_attack_me_upon_reveal: bool,
    pub team_disguised: bool,
    pub use_rider_stealth: bool,
    pub granted_by_special_power: bool,
}

impl Default for StealthUpdateModuleData {
    fn default() -> Self {
        Self {
            hint_detectable_states: 0,
            required_status: 0,
            forbidden_status: 0,
            disguise_reveal_fx: None,
            disguise_fx: None,
            stealth_speed: 0.0,
            friendly_opacity_min: 0.5,
            friendly_opacity_max: 1.0,
            reveal_distance_from_target: 0.0,
            disguise_transition_frames: 0,
            disguise_reveal_transition_frames: 0,
            pulse_frames: 30,
            stealth_delay: u32::MAX,
            stealth_level: 0,
            black_market_check_frames: 0,
            enemy_detection_eva_event: None,
            own_detection_eva_event: None,
            innate_stealth: true,
            order_idle_enemies_to_attack_me_upon_reveal: false,
            team_disguised: false,
            use_rider_stealth: false,
            granted_by_special_power: false,
        }
    }
}

/// The data one module block reads, by module data class.
// Each block's data is stored once, so the largest classes are not boxed.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum ModuleData {
    /// `ModuleData` itself, which reads no fields.
    Base,
    /// `DieModuleData`, and `DamDieModuleData`, which adds nothing.
    Die(DieModuleData),
    AutoHealBehavior(AutoHealBehaviorModuleData),
    StealthUpdate(StealthUpdateModuleData),
    /// `ActiveBodyModuleData`, and `StructureBodyModuleData`, which adds
    /// nothing.
    ActiveBody(ActiveBodyModuleData),
    HiveStructureBody(HiveStructureBodyModuleData),
    UndeadBody(UndeadBodyModuleData),
    FxListDie(FxListDieModuleData),
    CrushDie(CrushDieModuleData),
    CreateCrateDie(CreateCrateDieModuleData),
    CreateObjectDie(CreateObjectDieModuleData),
    EjectPilotDie(EjectPilotDieModuleData),
    SpecialPowerCompletionDie(SpecialPowerCompletionDieModuleData),
    RebuildHoleExposeDie(RebuildHoleExposeDieModuleData),
    UpgradeDie(UpgradeDieModuleData),
    InstantDeath(InstantDeathBehaviorModuleData),
    SlowDeath(SlowDeathBehaviorModuleData),
    JetSlowDeath(JetSlowDeathBehaviorModuleData),
    HelicopterSlowDeath(HelicopterSlowDeathBehaviorModuleData),
    BattleBusSlowDeath(BattleBusSlowDeathBehaviorModuleData),
    NeutronMissileSlowDeath(NeutronMissileSlowDeathBehaviorModuleData),
    /// `W3DModelDrawModuleData`, and `W3DOverlordAircraftDrawModuleData`,
    /// which adds nothing.
    W3DModelDraw(W3DModelDrawModuleData),
    /// `W3DTankDrawModuleData`, and `W3DOverlordTankDrawModuleData`.
    W3DTankDraw(W3DTankDrawModuleData),
    /// `W3DTruckDrawModuleData`, and `W3DOverlordTruckDrawModuleData`.
    W3DTruckDraw(W3DTruckDrawModuleData),
    W3DTankTruckDraw(W3DTankTruckDrawModuleData),
    W3DDependencyModelDraw(W3DDependencyModelDrawModuleData),
    W3DScienceModelDraw(W3DScienceModelDrawModuleData),
    W3DSupplyDraw(W3DSupplyDrawModuleData),
    W3DPropDraw(W3DPropDrawModuleData),
    W3DLaserDraw(W3DLaserDrawModuleData),
    W3DProjectileStreamDraw(W3DProjectileStreamDrawModuleData),
    W3DTreeDraw(W3DTreeDrawModuleData),
    /// `AIUpdateModuleData`, which `AIUpdateInterface`, `TransportAIUpdate`
    /// and `WanderAIUpdate` read.
    AiUpdate(AiUpdateModuleData),
    DeployStyleAiUpdate(DeployStyleAiUpdateModuleData),
    AssaultTransportAiUpdate(AssaultTransportAiUpdateModuleData),
    MissileAiUpdate(MissileAiUpdateModuleData),
    SupplyTruckAiUpdate(SupplyTruckAiUpdateModuleData),
    ChinookAiUpdate(ChinookAiUpdateModuleData),
    JetAiUpdate(JetAiUpdateModuleData),
    DeliverPayloadAiUpdate(DeliverPayloadAiUpdateModuleData),
    HackInternetAiUpdate(HackInternetAiUpdateModuleData),
    DozerAiUpdate(DozerAiUpdateModuleData),
    RailedTransportAiUpdate(RailedTransportAiUpdateModuleData),
    WorkerAiUpdate(WorkerAiUpdateModuleData),
    PhysicsBehavior(PhysicsBehaviorModuleData),
    /// `UpdateModuleData`, `CollideModuleData`, `DamageModuleData` and
    /// `BaseRegenerateUpdateModuleData` and `RadiusDecalUpdateModuleData`,
    /// whose tables are empty. Unlike [`ModuleData::Base`], an unknown field
    /// is reported as one.
    NoFields,
    Upgrade(UpgradeModuleData),
    ActiveShroudUpgrade(ActiveShroudUpgradeModuleData),
    CommandSetUpgrade(CommandSetUpgradeModuleData),
    CostModifierUpgrade(CostModifierUpgradeModuleData),
    ExperienceScalarUpgrade(ExperienceScalarUpgradeModuleData),
    GrantScienceUpgrade(GrantScienceUpgradeModuleData),
    MaxHealthUpgrade(MaxHealthUpgradeModuleData),
    ModelConditionUpgrade(ModelConditionUpgradeModuleData),
    ObjectCreationUpgrade(ObjectCreationUpgradeModuleData),
    RadarUpgrade(RadarUpgradeModuleData),
    ReplaceObjectUpgrade(ReplaceObjectUpgradeModuleData),
    StatusBitsUpgrade(StatusBitsUpgradeModuleData),
    SubObjectsUpgrade(SubObjectsUpgradeModuleData),
    UnpauseSpecialPowerUpgrade(UnpauseSpecialPowerUpgradeModuleData),
    OpenContain(OpenContainModuleData),
    GarrisonContain(GarrisonContainModuleData),
    /// `TransportContainModuleData`, which `RailedTransportContain` also
    /// reads.
    TransportContain(TransportContainModuleData),
    HealContain(HealContainModuleData),
    HelixContain(HelixContainModuleData),
    InternetHackContain(InternetHackContainModuleData),
    RiderChangeContain(RiderChangeContainModuleData),
    MobNexusContain(MobNexusContainModuleData),
    TunnelContain(TunnelContainModuleData),
    OverlordContain(OverlordContainModuleData),
    ParachuteContain(ParachuteContainModuleData),
    CaveContain(CaveContainModuleData),
    FlammableUpdate(FlammableUpdateModuleData),
    LifetimeUpdate(LifetimeUpdateModuleData),
    ProductionUpdate(ProductionUpdateModuleData),
    TransitionDamageFx(TransitionDamageFxModuleData),
    StealthDetectorUpdate(StealthDetectorUpdateModuleData),
    CommandButtonHuntUpdate(CommandButtonHuntUpdateModuleData),
    ToppleUpdate(ToppleUpdateModuleData),
    VeterancyGainCreate(VeterancyGainCreateModuleData),
    GrantUpgradeCreate(GrantUpgradeCreateModuleData),
    LockWeaponCreate(LockWeaponCreateModuleData),
    PoisonedBehavior(PoisonedBehaviorModuleData),
    FireWeaponWhenDeadBehavior(FireWeaponWhenDeadBehaviorModuleData),
    DefaultProductionExitUpdate(DefaultProductionExitUpdateModuleData),
    FireWeaponUpdate(FireWeaponUpdateModuleData),
    AutoFindHealingUpdate(AutoFindHealingUpdateModuleData),
    /// `SpecialPowerModuleData`, which `SpecialAbility` reads.
    SpecialPower(SpecialPowerModuleData),
    BaikonurLaunchPower(BaikonurLaunchPowerModuleData),
    CashHackSpecialPower(CashHackSpecialPowerModuleData),
    DefectorSpecialPower(DefectorSpecialPowerModuleData),
    OclSpecialPower(OclSpecialPowerModuleData),
    FireWeaponPower(FireWeaponPowerModuleData),
    SpyVisionSpecialPower(SpyVisionSpecialPowerModuleData),
    CashBountyPower(CashBountyPowerModuleData),
    CleanupAreaPower(CleanupAreaPowerModuleData),
    SpecialAbilityUpdate(SpecialAbilityUpdateModuleData),
    CountermeasuresBehavior(CountermeasuresBehaviorModuleData),
    HeightDieUpdate(HeightDieUpdateModuleData),
    RailroadBehavior(RailroadBehaviorModuleData),
    LaserUpdate(LaserUpdateModuleData),
    SlavedUpdate(SlavedUpdateModuleData),
    PointDefenseLaserUpdate(PointDefenseLaserUpdateModuleData),
    RepairDockUpdate(RepairDockUpdateModuleData),
    RailedTransportDockUpdate(RailedTransportDockUpdateModuleData),
    SupplyCenterDockUpdate(SupplyCenterDockUpdateModuleData),
    SupplyWarehouseDockUpdate(SupplyWarehouseDockUpdateModuleData),
    DumbProjectileBehavior(DumbProjectileBehaviorModuleData),
    GenerateMinefieldBehavior(GenerateMinefieldBehaviorModuleData),
    MobMemberSlavedUpdate(MobMemberSlavedUpdateModuleData),
    SupplyCenterProductionExitUpdate(SupplyCenterProductionExitUpdateModuleData),
    SpawnPointProductionExitUpdate(SpawnPointProductionExitUpdateModuleData),
    QueueProductionExitUpdate(QueueProductionExitUpdateModuleData),
    SpawnBehavior(SpawnBehaviorModuleData),
    PropagandaTowerBehavior(PropagandaTowerBehaviorModuleData),
    DeletionUpdate(DeletionUpdateModuleData),
    HordeUpdate(HordeUpdateModuleData),
    AnimationSteeringUpdate(AnimationSteeringUpdateModuleData),
    AutoDepositUpdate(AutoDepositUpdateModuleData),
    StructureCollapseUpdate(StructureCollapseUpdateModuleData),
    ParkingPlaceBehavior(ParkingPlaceBehaviorModuleData),
    RadarUpdate(RadarUpdateModuleData),
    BoneFXUpdate(BoneFxUpdateModuleData),
    CrateCollide(CrateCollideModuleData),
    ConvertToCarBombCrateCollide(ConvertToCarBombCrateCollideModuleData),
    ParticleUplinkCannonUpdate(ParticleUplinkCannonUpdateModuleData),
    BridgeBehavior(BridgeBehaviorModuleData),
    MissileLauncherBuildingUpdate(MissileLauncherBuildingUpdateModuleData),
    SpectreGunshipUpdate(SpectreGunshipUpdateModuleData),
    CleanupHazardUpdate(CleanupHazardUpdateModuleData),
    DemoTrapUpdate(DemoTrapUpdateModuleData),
    DynamicShroudClearingRangeUpdate(DynamicShroudClearingRangeUpdateModuleData),
    FireOCLAfterWeaponCooldownUpdate(FireOclAfterWeaponCooldownUpdateModuleData),
    HijackerUpdate(HijackerUpdateModuleData),
    StructureToppleUpdate(StructureToppleUpdateModuleData),
    TechBuildingBehavior(TechBuildingBehaviorModuleData),
    AssistedTargetingUpdate(AssistedTargetingUpdateModuleData),
    EMPUpdate(EmpUpdateModuleData),
    FloatUpdate(FloatUpdateModuleData),
    OCLUpdate(OclUpdateModuleData),
    PowerPlantUpdate(PowerPlantUpdateModuleData),
    SpectreGunshipDeploymentUpdate(SpectreGunshipDeploymentUpdateModuleData),
    VeterancyCrateCollide(VeterancyCrateCollideModuleData),
    MoneyCrateCollide(MoneyCrateCollideModuleData),
    SabotageInternetCenterCrateCollide(SabotageInternetCenterCrateCollideModuleData),
    SabotageMilitaryFactoryCrateCollide(SabotageMilitaryFactoryCrateCollideModuleData),
    SabotagePowerPlantCrateCollide(SabotagePowerPlantCrateCollideModuleData),
    SabotageSupplyCenterCrateCollide(SabotageSupplyCenterCrateCollideModuleData),
    SabotageSupplyDropzoneCrateCollide(SabotageSupplyDropzoneCrateCollideModuleData),
    SalvageCrateCollide(SalvageCrateCollideModuleData),
    UnitCrateCollide(UnitCrateCollideModuleData),
    FireWeaponCollide(FireWeaponCollideModuleData),
    FireWeaponWhenDamagedBehavior(FireWeaponWhenDamagedBehaviorModuleData),
    OverchargeBehavior(OverchargeBehaviorModuleData),
    RebuildHoleBehavior(RebuildHoleBehaviorModuleData),
    SpyVisionUpdate(SpyVisionUpdateModuleData),
    PilotFindVehicleUpdate(PilotFindVehicleUpdateModuleData),
    BattlePlanUpdate(BattlePlanUpdateModuleData),
    FireSpreadUpdate(FireSpreadUpdateModuleData),
    StickyBombUpdate(StickyBombUpdateModuleData),
    MinefieldBehavior(MinefieldBehaviorModuleData),
    NeutronMissileUpdate(NeutronMissileUpdateModuleData),
    WeaponBonusUpdate(WeaponBonusUpdateModuleData),
    DynamicGeometryInfoUpdate(DynamicGeometryInfoUpdateModuleData),
    FirestormDynamicGeometryInfoUpdate(FirestormDynamicGeometryInfoUpdateModuleData),
    NeutronBlastBehavior(NeutronBlastBehaviorModuleData),
    TensileFormationUpdate(TensileFormationUpdateModuleData),
    WaveGuideUpdate(WaveGuideUpdateModuleData),
    BeaconClientUpdate(BeaconClientUpdateModuleData),
    BunkerBusterBehavior(BunkerBusterBehaviorModuleData),
    CheckpointUpdate(CheckpointUpdateModuleData),
    EnemyNearUpdate(EnemyNearUpdateModuleData),
    FlightDeckBehavior(FlightDeckBehaviorModuleData),
    GrantStealthBehavior(GrantStealthBehaviorModuleData),
    LeafletDropBehavior(LeafletDropBehaviorModuleData),
    SmartBombTargetHomingUpdate(SmartBombTargetHomingUpdateModuleData),
    SupplyWarehouseCripplingBehavior(SupplyWarehouseCripplingBehaviorModuleData),
    ProneUpdate(ProneUpdateModuleData),
}

impl ModuleData {
    /// `ModuleData::isAiModuleData`: true only for `AIUpdateModuleData`
    /// and its subclasses.
    pub fn is_ai_module_data(&self) -> bool {
        self.ai_update().is_some()
    }

    /// The `UpgradeMuxData` of a module that is an upgrade mux: the
    /// upgrade modules and the behaviors that are upgrades too.
    pub fn upgrade_mux(&self) -> Option<&UpgradeMuxData> {
        Some(match self {
            Self::AutoHealBehavior(d) => &d.upgrade_mux,
            Self::FxListDie(d) => &d.upgrade_mux,
            Self::FireWeaponWhenDeadBehavior(d) => &d.upgrade_mux,
            Self::CountermeasuresBehavior(d) => &d.upgrade_mux,
            Self::GenerateMinefieldBehavior(d) => &d.upgrade_mux,
            Self::FireOCLAfterWeaponCooldownUpdate(d) => &d.upgrade_mux,
            Self::FireWeaponWhenDamagedBehavior(d) => &d.upgrade_mux,
            Self::SpyVisionUpdate(d) => &d.upgrade_mux,
            Self::Upgrade(d) => &d.upgrade_mux,
            Self::ActiveShroudUpgrade(d) => &d.upgrade.upgrade_mux,
            Self::CommandSetUpgrade(d) => &d.upgrade.upgrade_mux,
            Self::CostModifierUpgrade(d) => &d.upgrade.upgrade_mux,
            Self::ExperienceScalarUpgrade(d) => &d.upgrade.upgrade_mux,
            Self::GrantScienceUpgrade(d) => &d.upgrade.upgrade_mux,
            Self::MaxHealthUpgrade(d) => &d.upgrade.upgrade_mux,
            Self::ModelConditionUpgrade(d) => &d.upgrade.upgrade_mux,
            Self::ObjectCreationUpgrade(d) => &d.upgrade.upgrade_mux,
            Self::RadarUpgrade(d) => &d.upgrade.upgrade_mux,
            Self::ReplaceObjectUpgrade(d) => &d.upgrade.upgrade_mux,
            Self::StatusBitsUpgrade(d) => &d.upgrade.upgrade_mux,
            Self::SubObjectsUpgrade(d) => &d.upgrade.upgrade_mux,
            Self::UnpauseSpecialPowerUpgrade(d) => &d.upgrade.upgrade_mux,
            _ => return None,
        })
    }

    /// The `AIUpdateModuleData` part of AI module data.
    pub fn special_power_module(&self) -> Option<&SpecialPowerModuleData> {
        Some(match self {
            Self::SpecialPower(data) => data,
            Self::BaikonurLaunchPower(data) => &data.power,
            Self::CashHackSpecialPower(data) => &data.power,
            Self::DefectorSpecialPower(data) => &data.power,
            Self::OclSpecialPower(data) => &data.power,
            Self::FireWeaponPower(data) => &data.power,
            Self::SpyVisionSpecialPower(data) => &data.power,
            Self::CashBountyPower(data) => &data.power,
            Self::CleanupAreaPower(data) => &data.power,
            _ => return None,
        })
    }

    pub fn ai_update(&self) -> Option<&AiUpdateModuleData> {
        Some(match self {
            Self::AiUpdate(data) => data,
            Self::DeployStyleAiUpdate(data) => &data.ai,
            Self::AssaultTransportAiUpdate(data) => &data.ai,
            Self::MissileAiUpdate(data) => &data.ai,
            Self::SupplyTruckAiUpdate(data) => &data.ai,
            Self::ChinookAiUpdate(data) => &data.supply.ai,
            Self::JetAiUpdate(data) => &data.ai,
            Self::DeliverPayloadAiUpdate(data) => &data.ai,
            Self::HackInternetAiUpdate(data) => &data.ai,
            Self::DozerAiUpdate(data) => &data.ai,
            Self::RailedTransportAiUpdate(data) => &data.ai,
            Self::WorkerAiUpdate(data) => &data.ai,
            Self::FlightDeckBehavior(data) => &data.ai,
            _ => return None,
        })
    }

    pub(crate) fn ai_update_mut(&mut self) -> Option<&mut AiUpdateModuleData> {
        Some(match self {
            Self::AiUpdate(data) => data,
            Self::DeployStyleAiUpdate(data) => &mut data.ai,
            Self::AssaultTransportAiUpdate(data) => &mut data.ai,
            Self::MissileAiUpdate(data) => &mut data.ai,
            Self::SupplyTruckAiUpdate(data) => &mut data.ai,
            Self::ChinookAiUpdate(data) => &mut data.supply.ai,
            Self::JetAiUpdate(data) => &mut data.ai,
            Self::DeliverPayloadAiUpdate(data) => &mut data.ai,
            Self::HackInternetAiUpdate(data) => &mut data.ai,
            Self::DozerAiUpdate(data) => &mut data.ai,
            Self::RailedTransportAiUpdate(data) => &mut data.ai,
            Self::WorkerAiUpdate(data) => &mut data.ai,
            Self::FlightDeckBehavior(data) => &mut data.ai,
            _ => return None,
        })
    }
}

/// A module data class's `friend_newModuleData`: reads the block up to its
/// `End`.
pub type ModuleDataParser = fn(&mut Ini<'_>, &mut ModuleRefs<'_>) -> IniResult<ModuleData>;

/// A module data class's fields: reads `field` into the data, or returns
/// `Ok(false)` for a field none of the class's tables names. Tables are
/// tried in the order the class adds them, so the first one naming a field
/// wins.
pub(crate) type DataField<T> =
    fn(&mut Ini<'_>, &mut T, &mut ModuleRefs<'_>, &[u8]) -> IniResult<bool>;

/// A module data block being read.
struct Block<'r, 's, T> {
    data: T,
    refs: &'r mut ModuleRefs<'s>,
    field: DataField<T>,
}

fn block_field<T>(ini: &mut Ini<'_>, block: &mut Block<'_, '_, T>, name: &[u8]) -> IniResult<()> {
    if (block.field)(ini, &mut block.data, block.refs, name)? {
        return Ok(());
    }
    Err(ini.unknown_field(name))
}

/// `INI::initFromINIMulti` over a class's tables, starting from its
/// constructor's values.
fn read<T: Default>(
    ini: &mut Ini<'_>,
    refs: &mut ModuleRefs<'_>,
    field: DataField<T>,
) -> IniResult<T> {
    read_from(ini, refs, T::default(), field)
}

/// [`read`] from values a constructor needing the references made.
fn read_from<T>(
    ini: &mut Ini<'_>,
    refs: &mut ModuleRefs<'_>,
    data: T,
    field: DataField<T>,
) -> IniResult<T> {
    let mut block = Block { data, refs, field };
    ini.init_from_ini_any(&mut block, block_field::<T>)?;
    Ok(block.data)
}

/// The parser for a module data class, if it is ported.
pub fn data_parser(class: &str) -> Option<ModuleDataParser> {
    macro_rules! class {
        ($variant:ident, $field:expr) => {
            |ini, refs| Ok(ModuleData::$variant(read(ini, refs, $field)?))
        };
    }
    let parser: ModuleDataParser = match class {
        "ModuleData" => base,
        "DieModuleData" | "DamDieModuleData" => class!(Die, die_field),
        "AutoHealBehaviorModuleData" => class!(AutoHealBehavior, auto_heal_field),
        "StealthUpdateModuleData" => class!(StealthUpdate, stealth_update_field),
        "ActiveBodyModuleData" | "StructureBodyModuleData" => {
            class!(ActiveBody, body::active_body_field)
        }
        "HiveStructureBodyModuleData" => class!(HiveStructureBody, body::hive_structure_field),
        "UndeadBodyModuleData" => class!(UndeadBody, body::undead_field),
        "FXListDieModuleData" => class!(FxListDie, death::fx_list_die_field),
        "CrushDieModuleData" => class!(CrushDie, death::crush_die_field),
        "CreateCrateDieModuleData" => class!(CreateCrateDie, death::create_crate_die_field),
        "CreateObjectDieModuleData" => class!(CreateObjectDie, death::create_object_die_field),
        "EjectPilotDieModuleData" => class!(EjectPilotDie, death::eject_pilot_die_field),
        "SpecialPowerCompletionDieModuleData" => {
            class!(
                SpecialPowerCompletionDie,
                death::special_power_completion_die_field
            )
        }
        "RebuildHoleExposeDieModuleData" => {
            class!(RebuildHoleExposeDie, death::rebuild_hole_expose_die_field)
        }
        "UpgradeDieModuleData" => class!(UpgradeDie, death::upgrade_die_field),
        "InstantDeathBehaviorModuleData" => class!(InstantDeath, death::instant_death_field),
        "SlowDeathBehaviorModuleData" => class!(SlowDeath, death::slow_death_field),
        "JetSlowDeathBehaviorModuleData" => class!(JetSlowDeath, death::jet_slow_death_field),
        "HelicopterSlowDeathBehaviorModuleData" => {
            class!(HelicopterSlowDeath, death::helicopter_slow_death_field)
        }
        "BattleBusSlowDeathBehaviorModuleData" => {
            class!(BattleBusSlowDeath, death::battle_bus_slow_death_field)
        }
        "NeutronMissileSlowDeathBehaviorModuleData" => {
            class!(
                NeutronMissileSlowDeath,
                death::neutron_missile_slow_death_field
            )
        }
        "W3DModelDrawModuleData" | "W3DOverlordAircraftDrawModuleData" => {
            class!(W3DModelDraw, draw::model_draw_field)
        }
        "W3DTankDrawModuleData" | "W3DOverlordTankDrawModuleData" => {
            class!(W3DTankDraw, draw::tank_draw_field)
        }
        "W3DTruckDrawModuleData" | "W3DOverlordTruckDrawModuleData" => {
            class!(W3DTruckDraw, draw::truck_draw_field)
        }
        "W3DTankTruckDrawModuleData" => class!(W3DTankTruckDraw, draw::tank_truck_draw_field),
        "W3DDependencyModelDrawModuleData" => {
            class!(W3DDependencyModelDraw, draw::dependency_model_draw_field)
        }
        "W3DScienceModelDrawModuleData" => {
            class!(W3DScienceModelDraw, draw::science_model_draw_field)
        }
        "W3DSupplyDrawModuleData" => class!(W3DSupplyDraw, draw::supply_draw_field),
        "W3DPropDrawModuleData" => class!(W3DPropDraw, draw::prop_draw_field),
        "W3DLaserDrawModuleData" => class!(W3DLaserDraw, draw::laser_draw_field),
        "W3DProjectileStreamDrawModuleData" => {
            class!(W3DProjectileStreamDraw, draw::projectile_stream_draw_field)
        }
        "W3DTreeDrawModuleData" => class!(W3DTreeDraw, draw::tree_draw_field),
        "AIUpdateModuleData" => class!(AiUpdate, ai::ai_update_field),
        "DeployStyleAIUpdateModuleData" => class!(DeployStyleAiUpdate, ai::deploy_style_field),
        "AssaultTransportAIUpdateModuleData" => {
            class!(AssaultTransportAiUpdate, ai::assault_transport_field)
        }
        "MissileAIUpdateModuleData" => class!(MissileAiUpdate, ai::missile_field),
        "SupplyTruckAIUpdateModuleData" => class!(SupplyTruckAiUpdate, ai::supply_truck_field),
        "ChinookAIUpdateModuleData" => class!(ChinookAiUpdate, ai::chinook_field),
        "JetAIUpdateModuleData" => class!(JetAiUpdate, ai::jet_field),
        "DeliverPayloadAIUpdateModuleData" => {
            class!(DeliverPayloadAiUpdate, ai::deliver_payload_field)
        }
        "HackInternetAIUpdateModuleData" => class!(HackInternetAiUpdate, ai::hack_internet_field),
        "DozerAIUpdateModuleData" => class!(DozerAiUpdate, ai::dozer_field),
        "RailedTransportAIUpdateModuleData" => {
            class!(RailedTransportAiUpdate, ai::railed_transport_field)
        }
        "WorkerAIUpdateModuleData" => class!(WorkerAiUpdate, ai::worker_field),
        "PhysicsBehaviorModuleData" => |ini, refs| {
            let data = PhysicsBehaviorModuleData::new(refs);
            let data = read_from(ini, refs, data, physics::physics_field)?;
            Ok(ModuleData::PhysicsBehavior(data))
        },
        "UpdateModuleData"
        | "CollideModuleData"
        | "DamageModuleData"
        | "BaseRegenerateUpdateModuleData"
        | "RadiusDecalUpdateModuleData" => |ini, refs| {
            read::<()>(ini, refs, |_, _, _, _| Ok(false))?;
            Ok(ModuleData::NoFields)
        },
        "UpgradeModuleData" => class!(Upgrade, upgrade::upgrade_field),
        "ActiveShroudUpgradeModuleData" => {
            class!(ActiveShroudUpgrade, upgrade::active_shroud_field)
        }
        "CommandSetUpgradeModuleData" => class!(CommandSetUpgrade, upgrade::command_set_field),
        "CostModifierUpgradeModuleData" => {
            class!(CostModifierUpgrade, upgrade::cost_modifier_field)
        }
        "ExperienceScalarUpgradeModuleData" => {
            class!(ExperienceScalarUpgrade, upgrade::experience_scalar_field)
        }
        "GrantScienceUpgradeModuleData" => {
            class!(GrantScienceUpgrade, upgrade::grant_science_field)
        }
        "MaxHealthUpgradeModuleData" => class!(MaxHealthUpgrade, upgrade::max_health_field),
        "ModelConditionUpgradeModuleData" => {
            class!(ModelConditionUpgrade, upgrade::model_condition_field)
        }
        "ObjectCreationUpgradeModuleData" => {
            class!(ObjectCreationUpgrade, upgrade::object_creation_field)
        }
        "RadarUpgradeModuleData" => class!(RadarUpgrade, upgrade::radar_field),
        "ReplaceObjectUpgradeModuleData" => {
            class!(ReplaceObjectUpgrade, upgrade::replace_object_field)
        }
        "StatusBitsUpgradeModuleData" => class!(StatusBitsUpgrade, upgrade::status_bits_field),
        "SubObjectsUpgradeModuleData" => class!(SubObjectsUpgrade, upgrade::sub_objects_field),
        "UnpauseSpecialPowerUpgradeModuleData" => {
            class!(
                UnpauseSpecialPowerUpgrade,
                upgrade::unpause_special_power_field
            )
        }
        "OpenContainModuleData" => class!(OpenContain, contain::open_contain_field),
        "GarrisonContainModuleData" => class!(GarrisonContain, contain::garrison_field),
        "TransportContainModuleData" => class!(TransportContain, contain::transport_field),
        "HealContainModuleData" => class!(HealContain, contain::heal_field),
        "HelixContainModuleData" => class!(HelixContain, contain::helix_field),
        "InternetHackContainModuleData" => {
            class!(InternetHackContain, contain::internet_hack_field)
        }
        "RiderChangeContainModuleData" => class!(RiderChangeContain, contain::rider_change_field),
        "MobNexusContainModuleData" => class!(MobNexusContain, contain::mob_nexus_field),
        "TunnelContainModuleData" => class!(TunnelContain, contain::tunnel_field),
        "OverlordContainModuleData" => class!(OverlordContain, contain::overlord_field),
        "ParachuteContainModuleData" => class!(ParachuteContain, contain::parachute_field),
        "CaveContainModuleData" => class!(CaveContain, contain::cave_field),
        "FlammableUpdateModuleData" => class!(FlammableUpdate, update::flammable_field),
        "LifetimeUpdateModuleData" => class!(LifetimeUpdate, update::lifetime_field),
        "ProductionUpdateModuleData" => class!(ProductionUpdate, update::production_field),
        "TransitionDamageFXModuleData" => {
            class!(TransitionDamageFx, damage::transition_damage_fx_field)
        }
        "StealthDetectorUpdateModuleData" => {
            class!(StealthDetectorUpdate, update::stealth_detector_field)
        }
        "CommandButtonHuntUpdateModuleData" => {
            class!(CommandButtonHuntUpdate, update::command_button_hunt_field)
        }
        "ToppleUpdateModuleData" => class!(ToppleUpdate, update::topple_field),
        "VeterancyGainCreateModuleData" => {
            class!(VeterancyGainCreate, create::veterancy_gain_field)
        }
        "GrantUpgradeCreateModuleData" => class!(GrantUpgradeCreate, create::grant_upgrade_field),
        "LockWeaponCreateModuleData" => class!(LockWeaponCreate, create::lock_weapon_field),
        "PoisonedBehaviorModuleData" => class!(PoisonedBehavior, behavior::poisoned_field),
        "FireWeaponWhenDeadBehaviorModuleData" => {
            class!(
                FireWeaponWhenDeadBehavior,
                behavior::fire_weapon_when_dead_field
            )
        }
        "DefaultProductionExitUpdateModuleData" => {
            class!(
                DefaultProductionExitUpdate,
                update::default_production_exit_field
            )
        }
        "FireWeaponUpdateModuleData" => class!(FireWeaponUpdate, update::fire_weapon_update_field),
        "AutoFindHealingUpdateModuleData" => {
            class!(AutoFindHealingUpdate, update::auto_find_healing_field)
        }
        "SpecialAbilityModuleData" => {
            class!(SpecialPower, power::special_power_field)
        }
        "BaikonurLaunchPowerModuleData" => {
            class!(BaikonurLaunchPower, power::baikonur_launch_field)
        }
        "CashHackSpecialPowerModuleData" => class!(CashHackSpecialPower, power::cash_hack_field),
        "DefectorSpecialPowerModuleData" => class!(DefectorSpecialPower, power::defector_field),
        "OCLSpecialPowerModuleData" => class!(OclSpecialPower, power::ocl_special_power_field),
        "FireWeaponPowerModuleData" => class!(FireWeaponPower, power::fire_weapon_power_field),
        "SpyVisionSpecialPowerModuleData" => class!(SpyVisionSpecialPower, power::spy_vision_field),
        "CashBountyPowerModuleData" => class!(CashBountyPower, power::cash_bounty_field),
        "CleanupAreaPowerModuleData" => class!(CleanupAreaPower, power::cleanup_area_field),
        "SpecialAbilityUpdateModuleData" => {
            class!(SpecialAbilityUpdate, update::special_ability_update_field)
        }
        "CountermeasuresBehaviorModuleData" => {
            class!(CountermeasuresBehavior, behavior::countermeasures_field)
        }
        "HeightDieUpdateModuleData" => class!(HeightDieUpdate, update::height_die_field),
        "RailroadBehaviorModuleData" => |ini, refs| {
            let data = RailroadBehaviorModuleData::new(refs);
            let data = read_from(ini, refs, data, physics::railroad_field)?;
            Ok(ModuleData::RailroadBehavior(data))
        },
        "LaserUpdateModuleData" => class!(LaserUpdate, update::laser_update_field),
        "SlavedUpdateModuleData" => class!(SlavedUpdate, update::slaved_field),
        "PointDefenseLaserUpdateModuleData" => {
            class!(PointDefenseLaserUpdate, update::point_defense_laser_field)
        }
        "RepairDockUpdateModuleData" => {
            class!(RepairDockUpdate, dock::repair_dock_field)
        }
        "RailedTransportDockUpdateModuleData" => {
            class!(RailedTransportDockUpdate, dock::railed_transport_dock_field)
        }
        "SupplyCenterDockUpdateModuleData" => {
            class!(SupplyCenterDockUpdate, dock::supply_center_dock_field)
        }
        "SupplyWarehouseDockUpdateModuleData" => {
            class!(SupplyWarehouseDockUpdate, dock::supply_warehouse_dock_field)
        }
        "DumbProjectileBehaviorModuleData" => {
            class!(DumbProjectileBehavior, behavior::dumb_projectile_field)
        }
        "GenerateMinefieldBehaviorModuleData" => {
            class!(
                GenerateMinefieldBehavior,
                behavior::generate_minefield_field
            )
        }
        "MobMemberSlavedUpdateModuleData" => {
            class!(MobMemberSlavedUpdate, update::mob_member_slaved_field)
        }
        "SupplyCenterProductionExitUpdateModuleData" => {
            class!(
                SupplyCenterProductionExitUpdate,
                update::supply_center_production_exit_field
            )
        }
        "SpawnPointProductionExitUpdateModuleData" => {
            class!(
                SpawnPointProductionExitUpdate,
                update::spawn_point_production_exit_field
            )
        }
        "QueueProductionExitUpdateModuleData" => {
            class!(
                QueueProductionExitUpdate,
                update::queue_production_exit_field
            )
        }
        "SpawnBehaviorModuleData" => class!(SpawnBehavior, behavior::spawn_field),
        "PropagandaTowerBehaviorModuleData" => {
            class!(PropagandaTowerBehavior, behavior::propaganda_tower_field)
        }
        "DeletionUpdateModuleData" => class!(DeletionUpdate, update::deletion_field),
        "HordeUpdateModuleData" => class!(HordeUpdate, update::horde_field),
        "AnimationSteeringUpdateModuleData" => {
            class!(AnimationSteeringUpdate, update::animation_steering_field)
        }
        "AutoDepositUpdateModuleData" => class!(AutoDepositUpdate, update::auto_deposit_field),
        "StructureCollapseUpdateModuleData" => {
            class!(StructureCollapseUpdate, update::structure_collapse_field)
        }
        "ParkingPlaceBehaviorModuleData" => {
            class!(ParkingPlaceBehavior, behavior::parking_place_field)
        }
        "RadarUpdateModuleData" => class!(RadarUpdate, update::radar_field),
        "BoneFXUpdateModuleData" => class!(BoneFXUpdate, damage::bone_fx_update_field),
        "CrateCollideModuleData"
        | "ConvertToHijackedVehicleCrateCollideModuleData"
        | "SabotageCommandCenterCrateCollideModuleData"
        | "SabotageFakeBuildingCrateCollideModuleData"
        | "SabotageSuperweaponCrateCollideModuleData" => {
            class!(CrateCollide, collide::crate_collide_field)
        }
        "ConvertToCarBombCrateCollideModuleData" => class!(
            ConvertToCarBombCrateCollide,
            collide::convert_to_car_bomb_field
        ),
        "ParticleUplinkCannonUpdateModuleData" => class!(
            ParticleUplinkCannonUpdate,
            superweapon::particle_uplink_cannon_field
        ),
        "BridgeBehaviorModuleData" => class!(BridgeBehavior, behavior::bridge_field),
        "MissileLauncherBuildingUpdateModuleData" => class!(
            MissileLauncherBuildingUpdate,
            superweapon::missile_launcher_building_field
        ),
        "SpectreGunshipUpdateModuleData" => {
            class!(SpectreGunshipUpdate, superweapon::spectre_gunship_field)
        }
        "CleanupHazardUpdateModuleData" => {
            class!(CleanupHazardUpdate, update::cleanup_hazard_field)
        }
        "DemoTrapUpdateModuleData" => class!(DemoTrapUpdate, update::demo_trap_field),
        "DynamicShroudClearingRangeUpdateModuleData" => class!(
            DynamicShroudClearingRangeUpdate,
            update::dynamic_shroud_clearing_range_field
        ),
        "FireOCLAfterWeaponCooldownUpdateModuleData" => class!(
            FireOCLAfterWeaponCooldownUpdate,
            update::fire_ocl_after_weapon_cooldown_field
        ),
        "HijackerUpdateModuleData" => class!(HijackerUpdate, update::hijacker_field),
        "StructureToppleUpdateModuleData" => {
            class!(StructureToppleUpdate, update::structure_topple_field)
        }
        "TechBuildingBehaviorModuleData" => {
            class!(TechBuildingBehavior, update::tech_building_field)
        }
        "AssistedTargetingUpdateModuleData" => {
            class!(AssistedTargetingUpdate, update::assisted_targeting_field)
        }
        "EMPUpdateModuleData" => class!(EMPUpdate, update::emp_field),
        "FloatUpdateModuleData" => class!(FloatUpdate, update::float_field),
        "OCLUpdateModuleData" => class!(OCLUpdate, update::ocl_update_field),
        "PowerPlantUpdateModuleData" => class!(PowerPlantUpdate, update::power_plant_field),
        "SpectreGunshipDeploymentUpdateModuleData" => class!(
            SpectreGunshipDeploymentUpdate,
            superweapon::spectre_gunship_deployment_field
        ),
        "VeterancyCrateCollideModuleData" => {
            class!(VeterancyCrateCollide, collide::veterancy_crate_field)
        }
        "MoneyCrateCollideModuleData" => class!(MoneyCrateCollide, collide::money_crate_field),
        "SabotageInternetCenterCrateCollideModuleData" => class!(
            SabotageInternetCenterCrateCollide,
            collide::sabotage_internet_center_field
        ),
        "SabotageMilitaryFactoryCrateCollideModuleData" => class!(
            SabotageMilitaryFactoryCrateCollide,
            collide::sabotage_military_factory_field
        ),
        "SabotagePowerPlantCrateCollideModuleData" => class!(
            SabotagePowerPlantCrateCollide,
            collide::sabotage_power_plant_field
        ),
        "SabotageSupplyCenterCrateCollideModuleData" => class!(
            SabotageSupplyCenterCrateCollide,
            collide::sabotage_supply_center_field
        ),
        "SabotageSupplyDropzoneCrateCollideModuleData" => class!(
            SabotageSupplyDropzoneCrateCollide,
            collide::sabotage_supply_dropzone_field
        ),
        "SalvageCrateCollideModuleData" => {
            class!(SalvageCrateCollide, collide::salvage_crate_field)
        }
        "UnitCrateCollideModuleData" => class!(UnitCrateCollide, collide::unit_crate_field),
        "FireWeaponCollideModuleData" => {
            class!(FireWeaponCollide, collide::fire_weapon_collide_field)
        }
        "FireWeaponWhenDamagedBehaviorModuleData" => class!(
            FireWeaponWhenDamagedBehavior,
            update::fire_weapon_when_damaged_field
        ),
        "OverchargeBehaviorModuleData" => class!(OverchargeBehavior, update::overcharge_field),
        "RebuildHoleBehaviorModuleData" => class!(RebuildHoleBehavior, update::rebuild_hole_field),
        "SpyVisionUpdateModuleData" => class!(SpyVisionUpdate, update::spy_vision_field),
        "PilotFindVehicleUpdateModuleData" => {
            class!(PilotFindVehicleUpdate, update::pilot_find_vehicle_field)
        }
        "BattlePlanUpdateModuleData" => class!(BattlePlanUpdate, superweapon::battle_plan_field),
        "FireSpreadUpdateModuleData" => class!(FireSpreadUpdate, update::fire_spread_field),
        "StickyBombUpdateModuleData" => class!(StickyBombUpdate, update::sticky_bomb_field),
        "MinefieldBehaviorModuleData" => class!(MinefieldBehavior, behavior::minefield_field),
        "NeutronMissileUpdateModuleData" => {
            class!(NeutronMissileUpdate, superweapon::neutron_missile_field)
        }
        "WeaponBonusUpdateModuleData" => class!(WeaponBonusUpdate, update::weapon_bonus_field),
        "DynamicGeometryInfoUpdateModuleData" => class!(
            DynamicGeometryInfoUpdate,
            update::dynamic_geometry_info_field
        ),
        "FirestormDynamicGeometryInfoUpdateModuleData" => {
            class!(FirestormDynamicGeometryInfoUpdate, update::firestorm_field)
        }
        "NeutronBlastBehaviorModuleData" => {
            class!(NeutronBlastBehavior, behavior::neutron_blast_field)
        }
        "TensileFormationUpdateModuleData" => {
            class!(TensileFormationUpdate, update::tensile_formation_field)
        }
        "WaveGuideUpdateModuleData" => class!(WaveGuideUpdate, update::wave_guide_field),
        "BeaconClientUpdateModuleData" => class!(BeaconClientUpdate, update::beacon_client_field),
        "BunkerBusterBehaviorModuleData" => {
            class!(BunkerBusterBehavior, behavior::bunker_buster_field)
        }
        "CheckpointUpdateModuleData" => class!(CheckpointUpdate, update::checkpoint_field),
        "EnemyNearUpdateModuleData" => class!(EnemyNearUpdate, update::enemy_near_field),
        "FlightDeckBehaviorModuleData" => class!(FlightDeckBehavior, ai::flight_deck_field),
        "GrantStealthBehaviorModuleData" => {
            class!(GrantStealthBehavior, update::grant_stealth_field)
        }
        "LeafletDropBehaviorModuleData" => class!(LeafletDropBehavior, update::leaflet_drop_field),
        "SmartBombTargetHomingUpdateModuleData" => class!(
            SmartBombTargetHomingUpdate,
            update::smart_bomb_target_homing_field
        ),
        "SupplyWarehouseCripplingBehaviorModuleData" => class!(
            SupplyWarehouseCripplingBehavior,
            update::supply_warehouse_crippling_field
        ),
        "ProneUpdateModuleData" => class!(ProneUpdate, update::prone_field),
        _ => return None,
    };
    Some(parser)
}

/// `Module::friend_newModuleData`: `initFromINI` with a null field table,
/// "just so that an end token is required". Any field dereferences the
/// null table in the original; the port reports an unknown field.
fn base(ini: &mut Ini<'_>, _: &mut ModuleRefs<'_>) -> IniResult<ModuleData> {
    ini.init_from_ini(&mut (), &[])?;
    Ok(ModuleData::Base)
}

/// `ObjectStatusMaskType::parseFromINI` into a field already holding bits.
pub(crate) fn object_status_into(ini: &mut Ini<'_>, bits: &mut u128) -> IniResult<()> {
    parse_bit_flags(ini, &OBJECT_STATUS_NAMES, bits)
}

/// `DieMuxData::getFieldParse`.
pub(crate) fn die_mux_field(
    ini: &mut Ini<'_>,
    mux: &mut DieMuxData,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"DeathTypes" => mux.death_types = parse_all_or_none_flags(ini, &DEATH_NAMES)?,
        b"VeterancyLevels" => {
            mux.veterancy_levels = parse_all_or_none_flags(ini, &VETERANCY_NAMES)?
        }
        b"ExemptStatus" => object_status_into(ini, &mut mux.exempt_status)?,
        b"RequiredStatus" => object_status_into(ini, &mut mux.required_status)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `DieModuleData`: `BehaviorModuleData`'s (empty) table, then
/// `DieMuxData`'s.
pub(crate) fn die_field(
    ini: &mut Ini<'_>,
    data: &mut DieModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    die_mux_field(ini, &mut data.die_mux, field)
}

/// The rest of the line's tokens.
fn names(ini: &mut Ini<'_>) -> Vec<Vec<u8>> {
    std::iter::from_fn(|| ini.token_or_none(SEPS).map(<[u8]>::to_vec)).collect()
}

/// `UpgradeMuxData::getFieldParse`.
pub(crate) fn upgrade_mux_field(
    ini: &mut Ini<'_>,
    mux: &mut UpgradeMuxData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"TriggeredBy" => mux.activation_upgrade_names = names(ini),
        b"ConflictsWith" => mux.conflicting_upgrade_names = names(ini),
        b"RemovesUpgrades" => mux.removal_upgrade_names = names(ini),
        b"FXListUpgrade" => mux.fx_list_upgrade = refs.fx_list(ini)?,
        b"RequiresAllTriggers" => mux.requires_all_triggers = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

pub(crate) fn kind_of(ini: &mut Ini<'_>, bits: &mut u128) -> IniResult<()> {
    parse_bit_flags(ini, &KIND_OF_NAMES, bits)
}

/// `INI::parseParticleSystemTemplate`: the name is kept; it keys nothing.
pub(crate) fn particle_system(ini: &mut Ini<'_>) -> IniResult<Vec<u8>> {
    ini.token(SEPS).map(<[u8]>::to_vec)
}

/// `AutoHealBehaviorModuleData`: `UpdateModuleData`'s (empty) table, its
/// own, then `UpgradeMuxData`'s.
fn auto_heal_field(
    ini: &mut Ini<'_>,
    data: &mut AutoHealBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"StartsActive" => data.initially_active = ini.parse_bool()?,
        b"SingleBurst" => data.single_burst = ini.parse_bool()?,
        b"HealingAmount" => data.healing_amount = ini.parse_int()?,
        b"HealingDelay" => data.healing_delay = parse_duration_unsigned_int(ini)?,
        b"Radius" => data.radius = ini.parse_real()?,
        b"KindOf" => kind_of(ini, &mut data.kind_of)?,
        b"ForbiddenKindOf" => kind_of(ini, &mut data.forbidden_kind_of)?,
        b"RadiusParticleSystemName" => data.radius_particle_system = particle_system(ini)?,
        b"UnitHealPulseParticleSystemName" => {
            data.unit_heal_pulse_particle_system = particle_system(ini)?
        }
        b"StartHealingDelay" => data.start_healing_delay = parse_duration_unsigned_int(ini)?,
        b"AffectsWholePlayer" => data.affects_whole_player = ini.parse_bool()?,
        b"SkipSelfForHealing" => data.skip_self_for_healing = ini.parse_bool()?,
        _ => return upgrade_mux_field(ini, &mut data.upgrade_mux, refs, field),
    }
    Ok(true)
}

/// `Eva::parseEvaMessageFromIni`: a name from [`EVA_MESSAGE_NAMES`] (any
/// case); anything else is `ERROR_BAD_INI`.
fn eva_message(ini: &mut Ini<'_>) -> IniResult<Option<usize>> {
    let token = ini.token(SEPS)?;
    match scan_index_list(token, &EVA_MESSAGE_NAMES) {
        Some(index) => Ok(Some(index)),
        None => {
            let detail = format!("unknown EVA message {}", String::from_utf8_lossy(token));
            Err(ini.error(IniErrorKind::InvalidData, detail))
        }
    }
}

/// `StealthUpdateModuleData`: `UpdateModuleData`'s (empty) table, then its
/// own.
fn stealth_update_field(
    ini: &mut Ini<'_>,
    data: &mut StealthUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"StealthDelay" => data.stealth_delay = parse_duration_unsigned_int(ini)?,
        b"MoveThresholdSpeed" => data.stealth_speed = parse_velocity_real(ini)?,
        b"StealthForbiddenConditions" => {
            parse_bit_string32(ini, &STEALTH_LEVEL_NAMES, &mut data.stealth_level)?
        }
        b"HintDetectableConditions" => object_status_into(ini, &mut data.hint_detectable_states)?,
        b"RequiredStatus" => object_status_into(ini, &mut data.required_status)?,
        b"ForbiddenStatus" => object_status_into(ini, &mut data.forbidden_status)?,
        b"FriendlyOpacityMin" => data.friendly_opacity_min = ini.parse_percent_to_real()?,
        b"FriendlyOpacityMax" => data.friendly_opacity_max = ini.parse_percent_to_real()?,
        b"PulseFrequency" => data.pulse_frames = parse_duration_unsigned_int(ini)?,
        b"DisguisesAsTeam" => data.team_disguised = ini.parse_bool()?,
        b"RevealDistanceFromTarget" => data.reveal_distance_from_target = ini.parse_real()?,
        b"OrderIdleEnemiesToAttackMeUponReveal" => {
            data.order_idle_enemies_to_attack_me_upon_reveal = ini.parse_bool()?
        }
        b"DisguiseFX" => data.disguise_fx = refs.fx_list(ini)?,
        b"DisguiseRevealFX" => data.disguise_reveal_fx = refs.fx_list(ini)?,
        b"DisguiseTransitionTime" => {
            data.disguise_transition_frames = parse_duration_unsigned_int(ini)?
        }
        b"DisguiseRevealTransitionTime" => {
            data.disguise_reveal_transition_frames = parse_duration_unsigned_int(ini)?
        }
        b"InnateStealth" => data.innate_stealth = ini.parse_bool()?,
        b"UseRiderStealth" => data.use_rider_stealth = ini.parse_bool()?,
        b"EnemyDetectionEvaEvent" => data.enemy_detection_eva_event = eva_message(ini)?,
        b"OwnDetectionEvaEvent" => data.own_detection_eva_event = eva_message(ini)?,
        b"BlackMarketCheckDelay" => {
            data.black_market_check_frames = parse_duration_unsigned_int(ini)?
        }
        b"GrantedBySpecialPower" => data.granted_by_special_power = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`crate::thing::ModuleNugget::is_contain`] reads the interface bit
    /// for the name's `Contain` ending: they agree for every behavior.
    #[test]
    fn a_behavior_is_a_contain_by_its_interface_exactly_when_its_name_ends_in_contain() {
        for module in MODULES {
            if module.module_type != ModuleType::Behavior {
                continue;
            }
            assert_eq!(
                module.interfaces & MODULEINTERFACE_CONTAIN != 0,
                module.name.ends_with("Contain"),
                "{}",
                module.name
            );
        }
    }
}
