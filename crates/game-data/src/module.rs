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
use crate::player_template::VETERANCY_NAMES;
use crate::science::ScienceStore;
use crate::thing::KIND_OF_NAMES;
use crate::weapon::{WeaponStore, OBJECT_STATUS_NAMES};
use iron_dunes_core::name_key::{NameKey, NameKeyGenerator};
use iron_dunes_formats::ini::{scan_index_list, FieldParser, Ini, IniErrorKind, IniResult, SEPS};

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
#[derive(Debug, Clone, PartialEq)]
pub enum ModuleData {
    /// `ModuleData` itself, which reads no fields.
    Base,
    Die(DieModuleData),
    AutoHealBehavior(AutoHealBehaviorModuleData),
    StealthUpdate(StealthUpdateModuleData),
}

impl ModuleData {
    /// `ModuleData::isAiModuleData`: true only for `AIUpdateModuleData`
    /// and its subclasses, none of which is ported yet.
    pub fn is_ai_module_data(&self) -> bool {
        false
    }
}

/// A module data class's `friend_newModuleData`: reads the block up to its
/// `End`.
pub type ModuleDataParser = fn(&mut Ini<'_>, &mut ModuleRefs<'_>) -> IniResult<ModuleData>;

/// The parser for a module data class, if it is ported.
pub fn data_parser(class: &str) -> Option<ModuleDataParser> {
    Some(match class {
        "ModuleData" => base,
        "DieModuleData" => die,
        "AutoHealBehaviorModuleData" => auto_heal,
        "StealthUpdateModuleData" => stealth_update,
        _ => return None,
    })
}

/// `Module::friend_newModuleData`: `initFromINI` with a null field table,
/// "just so that an end token is required". Any field dereferences the
/// null table in the original; the port reports an unknown field.
fn base(ini: &mut Ini<'_>, _: &mut ModuleRefs<'_>) -> IniResult<ModuleData> {
    ini.init_from_ini(&mut (), &[])?;
    Ok(ModuleData::Base)
}

/// A module data class being read, with the stores its fields look up.
struct With<'r, 's, T> {
    data: T,
    refs: &'r mut ModuleRefs<'s>,
}

/// Reads one module data block with `fields` (the class's tables
/// concatenated base first: the first table naming a field wins).
fn read<'r, 's, T>(
    ini: &mut Ini<'_>,
    refs: &'r mut ModuleRefs<'s>,
    data: T,
    fields: &[(&[u8], FieldParser<With<'r, 's, T>>)],
) -> IniResult<T> {
    let mut with = With { data, refs };
    ini.init_from_ini(&mut with, fields)?;
    Ok(with.data)
}

/// `ObjectStatusMaskType::parseFromINI` into a field already holding bits.
fn object_status_into(ini: &mut Ini<'_>, bits: &mut u128) -> IniResult<()> {
    parse_bit_flags(ini, &OBJECT_STATUS_NAMES, bits)
}

/// The `DieMuxData` fields, for any data class embedding it as `die_mux`.
macro_rules! die_mux_fields {
    ($ty:ty, $($path:ident).+) => {{
        fn death_types(ini: &mut Ini<'_>, with: &mut $ty) -> IniResult<()> {
            with.data.$($path).+.death_types = parse_all_or_none_flags(ini, &DEATH_NAMES)?;
            Ok(())
        }
        fn veterancy_levels(ini: &mut Ini<'_>, with: &mut $ty) -> IniResult<()> {
            with.data.$($path).+.veterancy_levels = parse_all_or_none_flags(ini, &VETERANCY_NAMES)?;
            Ok(())
        }
        fn exempt_status(ini: &mut Ini<'_>, with: &mut $ty) -> IniResult<()> {
            object_status_into(ini, &mut with.data.$($path).+.exempt_status)
        }
        fn required_status(ini: &mut Ini<'_>, with: &mut $ty) -> IniResult<()> {
            object_status_into(ini, &mut with.data.$($path).+.required_status)
        }
        [
            (&b"DeathTypes"[..], death_types as FieldParser<$ty>),
            (b"VeterancyLevels", veterancy_levels),
            (b"ExemptStatus", exempt_status),
            (b"RequiredStatus", required_status),
        ]
    }};
}

/// `DieModuleData`: `BehaviorModuleData`'s (empty) table, then
/// `DieMuxData`'s.
fn die(ini: &mut Ini<'_>, refs: &mut ModuleRefs<'_>) -> IniResult<ModuleData> {
    let fields = die_mux_fields!(With<'_, '_, DieModuleData>, die_mux);
    Ok(ModuleData::Die(read(
        ini,
        refs,
        DieModuleData::default(),
        &fields,
    )?))
}

/// `UpgradeMuxData::getFieldParse`, for any data class embedding it as
/// `upgrade_mux`.
macro_rules! upgrade_mux_fields {
    ($ty:ty) => {{
        fn names(ini: &mut Ini<'_>) -> Vec<Vec<u8>> {
            std::iter::from_fn(|| ini.token_or_none(SEPS).map(<[u8]>::to_vec)).collect()
        }
        fn triggered_by(ini: &mut Ini<'_>, with: &mut $ty) -> IniResult<()> {
            with.data.upgrade_mux.activation_upgrade_names = names(ini);
            Ok(())
        }
        fn conflicts_with(ini: &mut Ini<'_>, with: &mut $ty) -> IniResult<()> {
            with.data.upgrade_mux.conflicting_upgrade_names = names(ini);
            Ok(())
        }
        fn removes_upgrades(ini: &mut Ini<'_>, with: &mut $ty) -> IniResult<()> {
            with.data.upgrade_mux.removal_upgrade_names = names(ini);
            Ok(())
        }
        fn fx_list_upgrade(ini: &mut Ini<'_>, with: &mut $ty) -> IniResult<()> {
            with.data.upgrade_mux.fx_list_upgrade = with.refs.fx_list(ini)?;
            Ok(())
        }
        fn requires_all_triggers(ini: &mut Ini<'_>, with: &mut $ty) -> IniResult<()> {
            with.data.upgrade_mux.requires_all_triggers = ini.parse_bool()?;
            Ok(())
        }
        [
            (&b"TriggeredBy"[..], triggered_by as FieldParser<$ty>),
            (b"ConflictsWith", conflicts_with),
            (b"RemovesUpgrades", removes_upgrades),
            (b"FXListUpgrade", fx_list_upgrade),
            (b"RequiresAllTriggers", requires_all_triggers),
        ]
    }};
}

/// A field parser storing `$parse(ini)?` into `with.data.$field`.
macro_rules! data_field {
    ($name:ident, $ty:ty, $field:ident, $parse:expr) => {
        fn $name(ini: &mut Ini<'_>, with: &mut $ty) -> IniResult<()> {
            with.data.$field = $parse(ini)?;
            Ok(())
        }
    };
}

/// A field parser storing an FX list lookup into `with.data.$field`.
macro_rules! fx_field {
    ($name:ident, $ty:ty, $field:ident) => {
        fn $name(ini: &mut Ini<'_>, with: &mut $ty) -> IniResult<()> {
            with.data.$field = with.refs.fx_list(ini)?;
            Ok(())
        }
    };
}

fn kind_of(ini: &mut Ini<'_>, bits: &mut u128) -> IniResult<()> {
    parse_bit_flags(ini, &KIND_OF_NAMES, bits)
}

/// `INI::parseParticleSystemTemplate`: the name is kept; it keys nothing.
fn particle_system(ini: &mut Ini<'_>) -> IniResult<Vec<u8>> {
    ini.token(SEPS).map(<[u8]>::to_vec)
}

/// `AutoHealBehaviorModuleData`: `UpdateModuleData`'s (empty) table, its
/// own, then `UpgradeMuxData`'s.
fn auto_heal(ini: &mut Ini<'_>, refs: &mut ModuleRefs<'_>) -> IniResult<ModuleData> {
    type W<'r, 's> = With<'r, 's, AutoHealBehaviorModuleData>;
    data_field!(starts_active, W<'_, '_>, initially_active, Ini::parse_bool);
    data_field!(single_burst, W<'_, '_>, single_burst, Ini::parse_bool);
    data_field!(healing_amount, W<'_, '_>, healing_amount, Ini::parse_int);
    data_field!(
        healing_delay,
        W<'_, '_>,
        healing_delay,
        parse_duration_unsigned_int
    );
    data_field!(radius, W<'_, '_>, radius, Ini::parse_real);
    data_field!(
        radius_ps,
        W<'_, '_>,
        radius_particle_system,
        particle_system
    );
    data_field!(
        pulse_ps,
        W<'_, '_>,
        unit_heal_pulse_particle_system,
        particle_system
    );
    data_field!(
        start_delay,
        W<'_, '_>,
        start_healing_delay,
        parse_duration_unsigned_int
    );
    data_field!(
        whole_player,
        W<'_, '_>,
        affects_whole_player,
        Ini::parse_bool
    );
    data_field!(skip_self, W<'_, '_>, skip_self_for_healing, Ini::parse_bool);
    fn kinds(ini: &mut Ini<'_>, with: &mut W<'_, '_>) -> IniResult<()> {
        kind_of(ini, &mut with.data.kind_of)
    }
    fn forbidden(ini: &mut Ini<'_>, with: &mut W<'_, '_>) -> IniResult<()> {
        kind_of(ini, &mut with.data.forbidden_kind_of)
    }
    let own: [(&[u8], FieldParser<W<'_, '_>>); 12] = [
        (b"StartsActive", starts_active),
        (b"SingleBurst", single_burst),
        (b"HealingAmount", healing_amount),
        (b"HealingDelay", healing_delay),
        (b"Radius", radius),
        (b"KindOf", kinds),
        (b"ForbiddenKindOf", forbidden),
        (b"RadiusParticleSystemName", radius_ps),
        (b"UnitHealPulseParticleSystemName", pulse_ps),
        (b"StartHealingDelay", start_delay),
        (b"AffectsWholePlayer", whole_player),
        (b"SkipSelfForHealing", skip_self),
    ];
    let fields: Vec<_> = own
        .into_iter()
        .chain(upgrade_mux_fields!(W<'_, '_>))
        .collect();
    let data = read(ini, refs, AutoHealBehaviorModuleData::default(), &fields)?;
    Ok(ModuleData::AutoHealBehavior(data))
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
fn stealth_update(ini: &mut Ini<'_>, refs: &mut ModuleRefs<'_>) -> IniResult<ModuleData> {
    type W<'r, 's> = With<'r, 's, StealthUpdateModuleData>;
    data_field!(delay, W<'_, '_>, stealth_delay, parse_duration_unsigned_int);
    data_field!(speed, W<'_, '_>, stealth_speed, parse_velocity_real);
    fn level(ini: &mut Ini<'_>, with: &mut W<'_, '_>) -> IniResult<()> {
        parse_bit_string32(ini, &STEALTH_LEVEL_NAMES, &mut with.data.stealth_level)
    }
    fn hint(ini: &mut Ini<'_>, with: &mut W<'_, '_>) -> IniResult<()> {
        object_status_into(ini, &mut with.data.hint_detectable_states)
    }
    fn required(ini: &mut Ini<'_>, with: &mut W<'_, '_>) -> IniResult<()> {
        object_status_into(ini, &mut with.data.required_status)
    }
    fn forbidden(ini: &mut Ini<'_>, with: &mut W<'_, '_>) -> IniResult<()> {
        object_status_into(ini, &mut with.data.forbidden_status)
    }
    data_field!(
        opacity_min,
        W<'_, '_>,
        friendly_opacity_min,
        Ini::parse_percent_to_real
    );
    data_field!(
        opacity_max,
        W<'_, '_>,
        friendly_opacity_max,
        Ini::parse_percent_to_real
    );
    data_field!(pulse, W<'_, '_>, pulse_frames, parse_duration_unsigned_int);
    data_field!(as_team, W<'_, '_>, team_disguised, Ini::parse_bool);
    data_field!(
        reveal_distance,
        W<'_, '_>,
        reveal_distance_from_target,
        Ini::parse_real
    );
    data_field!(
        order_idle,
        W<'_, '_>,
        order_idle_enemies_to_attack_me_upon_reveal,
        Ini::parse_bool
    );
    fx_field!(disguise_fx, W<'_, '_>, disguise_fx);
    fx_field!(disguise_reveal_fx, W<'_, '_>, disguise_reveal_fx);
    data_field!(
        transition,
        W<'_, '_>,
        disguise_transition_frames,
        parse_duration_unsigned_int
    );
    data_field!(
        reveal_transition,
        W<'_, '_>,
        disguise_reveal_transition_frames,
        parse_duration_unsigned_int
    );
    data_field!(innate, W<'_, '_>, innate_stealth, Ini::parse_bool);
    data_field!(rider, W<'_, '_>, use_rider_stealth, Ini::parse_bool);
    data_field!(enemy_eva, W<'_, '_>, enemy_detection_eva_event, eva_message);
    data_field!(own_eva, W<'_, '_>, own_detection_eva_event, eva_message);
    data_field!(
        black_market,
        W<'_, '_>,
        black_market_check_frames,
        parse_duration_unsigned_int
    );
    data_field!(
        granted,
        W<'_, '_>,
        granted_by_special_power,
        Ini::parse_bool
    );
    let fields: [(&[u8], FieldParser<W<'_, '_>>); 22] = [
        (b"StealthDelay", delay),
        (b"MoveThresholdSpeed", speed),
        (b"StealthForbiddenConditions", level),
        (b"HintDetectableConditions", hint),
        (b"RequiredStatus", required),
        (b"ForbiddenStatus", forbidden),
        (b"FriendlyOpacityMin", opacity_min),
        (b"FriendlyOpacityMax", opacity_max),
        (b"PulseFrequency", pulse),
        (b"DisguisesAsTeam", as_team),
        (b"RevealDistanceFromTarget", reveal_distance),
        (b"OrderIdleEnemiesToAttackMeUponReveal", order_idle),
        (b"DisguiseFX", disguise_fx),
        (b"DisguiseRevealFX", disguise_reveal_fx),
        (b"DisguiseTransitionTime", transition),
        (b"DisguiseRevealTransitionTime", reveal_transition),
        (b"InnateStealth", innate),
        (b"UseRiderStealth", rider),
        (b"EnemyDetectionEvaEvent", enemy_eva),
        (b"OwnDetectionEvaEvent", own_eva),
        (b"BlackMarketCheckDelay", black_market),
        (b"GrantedBySpecialPower", granted),
    ];
    let data = read(ini, refs, StealthUpdateModuleData::default(), &fields)?;
    Ok(ModuleData::StealthUpdate(data))
}
