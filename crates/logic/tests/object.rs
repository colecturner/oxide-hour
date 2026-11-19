use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::art::ArtLibrary;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::locomotor::{
    BIGNUM, IS_CLOSE_ENOUGH_DIST_3D, OFFSET_INCREASING, PRECISE_Z_POS,
};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, Helper, ModuleKind, ModuleState};
use iron_dunes_logic::object::{
    new_object, NewObjectContext, Object, ObjectList, CONSTRUCTION_COMPLETE, LAYER_GROUND,
};
use iron_dunes_logic::physics::ALLOW_BOUNCE;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::update::{Phase, UPDATE_SLEEP_FOREVER};
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
FXList FX_Nothing
End
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
  ProductionVeterancyLevel = Tank VETERAN
  ProductionVeterancyLevel = Recruit VETERAN
End
Science SCIENCE_Lacking
End
Science SCIENCE_Bought
  SciencePurchasePointCost = 1
End
Science SCIENCE_Dear
  SciencePurchasePointCost = 2
End
Weapon Gun
End
Weapon Rifle
  AttackRange = 100.0
  PrimaryDamage = 10.0
End
Weapon TrapBlast
  PrimaryDamage = 7.0
  PrimaryDamageRadius = 10.0
  SecondaryDamage = 3.0
  SecondaryDamageRadius = 40.0
  DamageType = EXPLOSION
End
Weapon Sweep
  AttackRange = 100.0
  PrimaryDamage = 1.0
  DamageType = DISARM
  AntiMine = Yes
  AntiGround = Yes
  ClipSize = 5
End
Weapon NetworkedRifle
  AttackRange = 100.0
  PrimaryDamage = 1.0
  RequestAssistRange = 150.0
End
Weapon ShellGun
  AttackRange = 100.0
  PrimaryDamage = 30.0
  PrimaryDamageRadius = 5.0
  WeaponSpeed = 150.0
  DelayBetweenShots = 10000
  ProjectileObject = TestShell
End
Weapon MissileGun
  AttackRange = 100.0
  PrimaryDamage = 30.0
  PrimaryDamageRadius = 5.0
  WeaponSpeed = 150.0
  DelayBetweenShots = 10000
  ProjectileObject = TestMissile
End
Weapon PlaceMissileGun
  AttackRange = 100.0
  PrimaryDamage = 30.0
  PrimaryDamageRadius = 5.0
  WeaponSpeed = 150.0
  DelayBetweenShots = 10000
  ProjectileObject = PlaceMissile
End
Weapon StreamGun
  AttackRange = 100.0
  PrimaryDamage = 30.0
  PrimaryDamageRadius = 5.0
  WeaponSpeed = 150.0
  DelayBetweenShots = 10
  ProjectileObject = TestShell
  ProjectileStreamName = TestStream
End
Weapon SlowRifle
  AttackRange = 100.0
  PrimaryDamage = 30.0
  WeaponSpeed = 150.0
  DelayBetweenShots = 10000
End
Weapon Knife
  AttackRange = 5.0
  PrimaryDamage = 50.0
End
Object Rock
  KindOf = SHRUBBERY
  Body = InactiveBody ModuleTag_Body
  End
End
Object Tank
  KindOf = SELECTABLE CAN_BE_REPULSED
  VisionRange = 150
  ExperienceRequired = 0 50 100 200
  OcclusionDelay = 1000
  WeaponSet
    Weapon = PRIMARY Gun
  End
  Body = ActiveBody ModuleTag_Body
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
  End
End
Object Derrick
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AutoDepositUpdate ModuleTag_Deposit
    DepositTiming = 100
    DepositAmount = 10
    UpgradedBoost = UpgradeType:Upgrade_Boost Boost:5
  End
  Behavior = SupplyWarehouseDockUpdate ModuleTag_Dock
  End
  Behavior = GarrisonContain ModuleTag_Garrison
    ContainMax = 5
  End
  Behavior = BaseRegenerateUpdate ModuleTag_Regen
  End
End
Upgrade Upgrade_Boost
  Type = PLAYER
End
ObjectCreationList OCL_Fuse
  CreateObject
    ObjectNames = Barrel
    Count = 2
    Offset = X:5 Y:0 Z:0
    Disposition = LIKE_EXISTING
  End
  CreateObject
    ObjectNames = Barrel
    Disposition = SEND_IT_FLYING
    DispositionIntensity = 1.0
  End
End
CrateData Crate_Sure
  CreationChance = 1.0
  CrateObject = Goods 1.0
End
CrateData Crate_Veteran
  CreationChance = 1.0
  VeterancyLevel = HEROIC
  CrateObject = Goods 1.0
End
CrateData Crate_Killer
  CreationChance = 1.0
  KilledByType = VEHICLE
  CrateObject = Goods 1.0
End
Object Goods
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
End
Object Pinata
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Behavior = LifetimeUpdate ModuleTag_Life
    MinLifetime = 33
    MaxLifetime = 33
  End
  Behavior = CreateCrateDie ModuleTag_Death
    CrateData = Crate_Sure
    CrateData = Crate_Veteran
    CrateData = Crate_Killer
  End
End
Object Pallbearer
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
End
Object Hearse
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Behavior = LifetimeUpdate ModuleTag_Life
    MinLifetime = 66
    MaxLifetime = 66
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 3
    Slots = 3
    InitialPayload = Pallbearer 1
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
End
Object Phoenix
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Behavior = LifetimeUpdate ModuleTag_Life
    MinLifetime = 33
    MaxLifetime = 33
  End
  Behavior = CreateObjectDie ModuleTag_Death
    CreationList = OCL_Fuse
    TransferPreviousHealth = Yes
  End
End
Object Fuse
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Behavior = LifetimeUpdate ModuleTag_Life
    MinLifetime = 33
    MaxLifetime = 33
  End
  Behavior = InstantDeathBehavior ModuleTag_Death
    OCL = OCL_Fuse
  End
End
ObjectCreationList OCL_CrateDrop
  DeliverPayload
    Transport = CargoPlane
    StartAtPreferredHeight = Yes
    StartAtMaxSpeed = Yes
    MaxAttempts = 2
    DropOffset = X:0 Y:0 Z:-5
    DropDelay = 100
    PutInContainer = CrateChute
    Payload = DropCrate 2
    ParachuteDirectly = Yes
    DeliveryDistance = 60
  End
End
Locomotor Rotor
  Surfaces = AIR
  Appearance = HOVER
  Apply2DFrictionWhenAirborne = Yes
  ZAxisBehavior = SURFACE_RELATIVE_HEIGHT
  PreferredHeight = 10
  PreferredHeightDamping = 0.5
  Speed = 60
  TurnRate = 360
  Acceleration = 600
  Lift = 1800
  Braking = 600
  SpeedLimitZ = 60
End
Locomotor GunshipRotor
  Surfaces = AIR
  Appearance = HOVER
  ZAxisBehavior = SURFACE_RELATIVE_HEIGHT
  PreferredHeight = 10
  PreferredHeightDamping = 0.5
  Speed = 60
  TurnRate = 360
  Acceleration = 600
  Lift = 1800
  Braking = 600
  SpeedLimitZ = 60
  AllowAirborneMotiveForce = Yes
End
Locomotor CargoWing
  Surfaces = AIR
  Appearance = WINGS
  ZAxisBehavior = ABSOLUTE_HEIGHT
  PreferredHeight = 100
  Lift = 3600
  Speed = 30
  MinSpeed = 30
  Acceleration = 300
  Braking = 300
  TurnRate = 90
End
Locomotor ChuteOpen
  Surfaces = AIR
  Speed = 60
  TurnRate = 120
  Acceleration = 60
  Lift = 3600
  Braking = 100
  PreferredHeight = -1
  SpeedLimitZ = 15
  AllowAirborneMotiveForce = Yes
  ZAxisBehavior = SURFACE_RELATIVE_HEIGHT
  Appearance = HOVER
  PitchStiffness = 0.02
  RollStiffness = 0.02
  PitchDamping = 0.01
  RollDamping = 0.01
  CloseEnoughDist = 50
  CloseEnoughDist3D = Yes
End
Locomotor ChuteFalling
  Surfaces = AIR
  PreferredHeight = -1
  SpeedLimitZ = 999999
  AllowAirborneMotiveForce = Yes
  ZAxisBehavior = SURFACE_RELATIVE_HEIGHT
  Appearance = HOVER
End
Object CargoPlane
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL CargoWing
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 10
    AllowInsideKindOf = PARACHUTABLE
    NumberOfExitPaths = 0
    DoorOpenTime = 0
    OrientLikeContainerOnExit = Yes
    KeepContainerVelocityOnExit = Yes
  End
End
Object CrateChute
  KindOf = PARACHUTE UNATTACKABLE
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL ChuteOpen
  Locomotor = SET_FREEFALL ChuteFalling
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Behavior = ParachuteContain ModuleTag_Contain
    ParachuteOpenDist = 12.5
    AllowInsideKindOf = PARACHUTABLE
  End
  Behavior = DestroyDie ModuleTag_Destroy
  End
End
Object DropCrate
  KindOf = PARACHUTABLE CRATE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
End
Object DropSite
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_CrateDrop
    MinDelay = 10000
    MaxDelay = 10000
    CreateAtEdge = Yes
  End
End
Object Spawner
  Behavior = OCLUpdate ModuleTag_OCL
    MinDelay = 1000
    MaxDelay = 2000
  End
End
Object Barrel
  Body = ActiveBody ModuleTag_Body
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
  End
End
Object Unarmed
  VisionRange = 100
  ShroudClearingRange = 300
  WeaponSet
    Weapon = PRIMARY None
  End
End
Object Varied
  BuildVariations = Tank Missing Unarmed
End
Locomotor Feet
  Surfaces = GROUND
  CloseEnoughDist3D = Yes
  PreferredHeight = 3
End
Locomotor Hover
  Surfaces = WATER AIR
  WanderLengthFactor = 2
End
Locomotor Legs
  Surfaces = GROUND
  Appearance = TWO_LEGS
End
Object Walker
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Locomotor Lifter
  Surfaces = GROUND
  Appearance = HOVER
  ZAxisBehavior = ABSOLUTE_HEIGHT
  PreferredHeight = 10
  Lift = 3600
End
Object Hoverer
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
  End
  Locomotor = SET_NORMAL Lifter
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Locomotor Wing
  Surfaces = AIR
  Appearance = WINGS
  ZAxisBehavior = ABSOLUTE_HEIGHT
  PreferredHeight = 10
  Lift = 3600
  Speed = 30
  MinSpeed = 30
  Acceleration = 300
  Braking = 300
  TurnRate = 90
End
Object Glider
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
  End
  Locomotor = SET_NORMAL Wing
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object MobNexus
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = MobMember
    OneShot = Yes
  End
  Behavior = SupplyCenterProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:30 Y:0 Z:0
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object MobMember
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = MobMemberSlavedUpdate ModuleTag_Mob
    MustCatchUpRadius = 0
  End
  Locomotor = SET_NORMAL Legs
  Locomotor = SET_PANIC Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object DeckCarrier
  KindOf = FS_AIRFIELD
  Behavior = FlightDeckBehavior ModuleTag_Deck
    NumRunways = 1
    NumSpacesPerRunway = 1
    Runway1Spaces = Space1
    PayloadTemplate = DeckJet
    HealAmountPerSecond = 30
    ParkingCleanupPeriod = 3000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object DeckJet
  Behavior = JetAIUpdate ModuleTag_AI
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 50
  End
  Locomotor = SET_NORMAL Legs
  Locomotor = SET_TAXIING Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Fighter
  Behavior = JetAIUpdate ModuleTag_AI
    ReturnToBaseIdleTime = 1000
  End
  Locomotor = SET_NORMAL Legs
  Locomotor = SET_TAXIING Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Dozer
  Behavior = DozerAIUpdate ModuleTag_AI
    BoredTime = 100
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Worker
  Behavior = WorkerAIUpdate ModuleTag_AI
    BoredTime = 200
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Locomotor Wheels
  Surfaces = GROUND
  Speed = 30
  MinSpeed = 1
  Acceleration = 100
  Braking = 100
  TurnRate = 360
  MinTurnSpeed = 0
  Appearance = FOUR_WHEELS
End
Object Hauler
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = SupplyTruckAIUpdate ModuleTag_AI
    MaxBoxes = 2
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 300
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Ferry
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = ChinookAIUpdate ModuleTag_AI
    MaxBoxes = 2
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 300
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Laborer
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = WorkerAIUpdate ModuleTag_AI
    MaxBoxes = 2
    BoredTime = 100000
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 300
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Picket
  ShroudClearingRange = 200.0
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 50.0
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 20
  End
  Locomotor = SET_NORMAL Legs
End
Object Rookie
  ShroudClearingRange = 200.0
  KindOf = INFANTRY
  ExperienceValue = 5 5 5 5
  ExperienceRequired = 0 5 10 20
  IsTrainable = Yes
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 50.0
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 20
  End
  Locomotor = SET_NORMAL Legs
End
Locomotor Stride
  Surfaces = GROUND
  Speed = 60
  MinSpeed = 0
  Acceleration = 200
  Braking = 200
  TurnRate = 360
  Appearance = TWO_LEGS
End
Object Grotto
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = CaveContain ModuleTag_Contain
    CaveIndex = 2
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
End
Object Lookout
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20.0
End
Object Warren
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = TunnelContain ModuleTag_Contain
    TimeForFullHeal = 5000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
End
Object ArmedWarren
  KindOf = STRUCTURE
  VisionRange = 150.0
  ShroudClearingRange = 200.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = TunnelContain ModuleTag_Contain
    TimeForFullHeal = 5000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
End
Object Bystander
  ShroudClearingRange = 200.0
  KindOf = INFANTRY CAN_BE_REPULSED
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100000.0
    InitialHealth = 100000.0
  End
  VisionRange = 60.0
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Locomotor = SET_NORMAL Stride
  Locomotor = SET_PANIC Stride
  Locomotor = SET_WANDER Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Trooper
  ShroudClearingRange = 200.0
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 50.0
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Copter
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = HelixContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object TunnelRat
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100000.0
    InitialHealth = 100000.0
  End
  VisionRange = 50.0
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Locomotor = SET_NORMAL Stride
End
Object Hijacker
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 50.0
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Behavior = ConvertToHijackedVehicleCrateCollide ModuleTag_Hijack
    RequiredKindOf = VEHICLE
    ForbiddenKindOf = STRUCTURE
  End
  Locomotor = SET_NORMAL Stride
End
Object Pilot
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 50.0
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Behavior = VeterancyCrateCollide ModuleTag_Veterancy
    RequiredKindOf = VEHICLE
    ForbiddenKindOf = DOZER
    IsPilot = Yes
  End
  Behavior = PilotFindVehicleUpdate ModuleTag_Find
    ScanRate = 100
    ScanRange = 200
    MinHealth = 0.5
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object PromotedTruck
  KindOf = VEHICLE
  IsTrainable = Yes
  ExperienceValue = 5 5 5 5
  ExperienceRequired = 0 5 10 20
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
End
Object ReplacingJet
  Behavior = JetAIUpdate ModuleTag_AI
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Locomotor = SET_NORMAL Legs
  Locomotor = SET_TAXIING Legs
  BuildCost = 100
  BuildTime = 1.0
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
CommandButton Command_BuildReplacingJet
  Command = UNIT_BUILD
  Object = ReplacingJet
End
CommandSet ReplacingCarrierSet
  1 = Command_BuildReplacingJet
End
Object ReplacingCarrier
  KindOf = FS_AIRFIELD
  CommandSet = ReplacingCarrierSet
  Behavior = FlightDeckBehavior ModuleTag_Deck
    NumRunways = 1
    NumSpacesPerRunway = 1
    Runway1Spaces = Space1
    Runway1Creation = CreateA CreateB
    PayloadTemplate = ReplacingJet
    ReplacementDelay = 10000
    DockAnimationDelay = 1000
    LandingDeckHeightOffset = 5.0
    ParkingCleanupPeriod = 3000
  End
  Behavior = ProductionUpdate ModuleTag_Production
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
SpecialPower CleanupSpot
  Enum = SPECIAL_INVALID
End
Object Spill
  KindOf = CLEANUP_HAZARD
  Behavior = DestroyDie ModuleTag_Die
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Cleaner
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Stride
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Rifle
  End
  Behavior = CleanupHazardUpdate ModuleTag_Cleanup
    WeaponSlot = PRIMARY
    ScanRate = 100
    ScanRange = 150
  End
  Behavior = CleanupAreaPower ModuleTag_Power
    SpecialPowerTemplate = CleanupSpot
    MaxMoveDistanceFromLocation = 300
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
SpecialPower DisguiseAsTank
  Enum = SPECIAL_DISGUISE_AS_VEHICLE
  ReloadTime = 1000
End
Object DisguisedTankModel
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
CommandButton Command_DisguiseAsTank
  Command = SPECIAL_POWER
  SpecialPower = DisguiseAsTank
End
Object BombTruck
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Stride
  Behavior = StealthUpdate ModuleTag_Stealth
    StealthDelay = 100
    InnateStealth = No
    DisguisesAsTeam = Yes
    DisguiseTransitionTime = 300
    DisguiseRevealTransitionTime = 300
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = DisguiseAsTank
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = DisguiseAsTank
    StartAbilityRange = 50
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object GenericRope
End
Object Rappeller
  KindOf = INFANTRY CAN_RAPPEL
  TransportSlotCount = 1
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Locomotor = SET_NORMAL Stride
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2.0
End
Object DropBunker
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 15.0
  GeometryMinorRadius = 15.0
  GeometryHeight = 20.0
End
Object DropLifter
  KindOf = VEHICLE
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = ChinookAIUpdate ModuleTag_AI
    MinDropHeight = 5
    NumRopes = 2
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Grenadier
  KindOf = INFANTRY
  TransportSlotCount = 1
  WeaponSet
    Weapon = PRIMARY ShellGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
SpecialPower LaunchRocket
  Enum = SPECIAL_LAUNCH_BAIKONUR_ROCKET
  ReloadTime = 1000
End
Object RocketPad
  Behavior = BaikonurLaunchPower ModuleTag_Launch
    SpecialPowerTemplate = LaunchRocket
    DetonationObject = Nothing
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
End
CommandButton Command_LaunchRocket
  Command = SPECIAL_POWER
  SpecialPower = LaunchRocket
End
Weapon SelfBlast
  AttackRange = 100.0
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 30.0
  RadiusDamageAffects = ENEMIES SUICIDE
End
Weapon SelfShot
  AttackRange = 100.0
  PrimaryDamage = 10.0
  RadiusDamageAffects = ENEMIES SUICIDE
End
Object Bomber
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY SelfBlast
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
End
Object Shooter
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY SelfShot
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
End
Object Subduable
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
    SubdualDamageCap = 150
    SubdualDamageHealRate = 100
    SubdualDamageHealAmount = 50
  End
End
Object Gunship
  KindOf = VEHICLE
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Locomotor = SET_NORMAL GunshipRotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object CrashingCopter
  KindOf = VEHICLE
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = HelicopterSlowDeathBehavior ModuleTag_Death
    DestructionDelay = 99999999
    SpiralOrbitTurnRate = 140.0
    SpiralOrbitForwardSpeed = 350.0
    SpiralOrbitForwardSpeedDamping = .9999
    MaxBraking = 190
    MinSelfSpin = 100
    MaxSelfSpin = 300
    SelfSpinUpdateDelay = 100
    SelfSpinUpdateAmount = 10
    FallHowFast = 12.0%
    MinBladeFlyOffDelay = 100
    MaxBladeFlyOffDelay = 100
    DelayFromGroundToFinalDeath = 100
    FinalRubbleObject = CopterRubble
  End
  Locomotor = SET_NORMAL GunshipRotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object CopterRubble
End
Weapon LongGun
  AttackRange = 100.0
  MinimumAttackRange = 40.0
  PrimaryDamage = 10.0
End
Object LongGunship
  KindOf = VEHICLE
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  WeaponSet
    Weapon = PRIMARY LongGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Locomotor = SET_NORMAL GunshipRotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Weapon Firestorm
  AttackRange = 100.0
  PrimaryDamage = 50.0
  PrimaryDamageRadius = 5.0
End
Weapon Pounder
  AttackRange = 100.0
  PrimaryDamage = 1.0
  PrimaryDamageRadius = 5.0
  DelayBetweenShots = 100
  HistoricBonusTime = 1000
  HistoricBonusRadius = 20
  HistoricBonusCount = 3
  HistoricBonusWeapon = Firestorm
End
Object PounderTank
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY Pounder
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
End
Object Wanderer
  Behavior = WanderAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL Feet
End
Object AssaultRoller
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = AssaultTransportAIUpdate ModuleTag_AI
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 4
    AllowInsideKindOf = INFANTRY
    InitialPayload = Rifleman 2
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object HiveSite
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:0 Y:0 Z:0
    NaturalRallyPoint = X:10 Y:0 Z:0
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnReplaceDelay = 100000
    SpawnTemplateName = HiveDrone
  End
  Body = HiveStructureBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
    PropagateDamageTypesToSlavesWhenExisting = NONE +EXPLOSION
    SwallowDamageTypesIfSlavesNotExisting = NONE +EXPLOSION
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object HiveDrone
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 50.0
    InitialHealth = 50.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object RebuildableShack
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = RebuildHoleExposeDie ModuleTag_Hole
    HoleName = ShackHole
    HoleMaxHealth = 50.0
  End
  Geometry = BOX
  GeometryMajorRadius = 15.0
  GeometryMinorRadius = 12.0
  GeometryHeight = 10.0
End
Object ShackHole
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10.0
    InitialHealth = 10.0
  End
  Behavior = RebuildHoleBehavior ModuleTag_Rebuild
    WorkerObjectName = Walker
    WorkerRespawnDelay = 1000
    HoleHealthRegen%PerSecond = 30%
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object BusRider
  KindOf = INFANTRY
  TransportSlotCount = 1
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Locomotor = SET_NORMAL Legs
End
Object UndeadBus
  KindOf = VEHICLE
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Body = UndeadBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
    SecondLifeMaxHealth = 50.0
  End
  Behavior = BattleBusSlowDeathBehavior ModuleTag_Death
    ThrowForce = 100.0
    PercentDamageToPassengers = 50%
    EmptyHulkDestructionDelay = 1000
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 4
    AllowInsideKindOf = INFANTRY
    InitialPayload = BusRider 1
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object MineCharge
  KindOf = BOOBY_TRAP
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1.0
    InitialHealth = 1.0
  End
  Behavior = StickyBombUpdate ModuleTag_Bomb
    OffsetZ = 5.0
    GeometryBasedDamageWeapon = TrapBlast
  End
End
Object StuckCharge
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1.0
    InitialHealth = 1.0
  End
  Behavior = StickyBombUpdate ModuleTag_Bomb
    OffsetZ = 5.0
  End
End
Object TroopTruck
  ShroudClearingRange = 200.0
  KindOf = VEHICLE TRANSPORT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
End
Object CivilianHouse
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 10.0
  Behavior = GarrisonContain ModuleTag_Garrison
    ContainMax = 1
  End
End
Object Spotter
  ShroudClearingRange = 200.0
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 50.0
  WeaponSet
    Weapon = PRIMARY NetworkedRifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 20
  End
  Behavior = AssistedTargetingUpdate ModuleTag_Assist
    AssistingClipSize = 3
    AssistingWeaponSlot = PRIMARY
  End
  Locomotor = SET_NORMAL Legs
End
Object Chaser
  ShroudClearingRange = 200.0
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 200.0
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 20
    Turret
      ControlledWeaponSlots = PRIMARY
      TurretTurnRate = 1800
    End
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
  End
  Locomotor = SET_NORMAL Wheels
End
Locomotor Spinner
  Surfaces = GROUND
  Speed = 30
  Acceleration = 100
  Braking = 100
  TurnRate = 90
  MinTurnSpeed = 0
  Appearance = TREADS
End
Object InPlaceTurner
  ShroudClearingRange = 200.0
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 200.0
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 20
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
  End
  Locomotor = SET_NORMAL Spinner
End
Object WideTurner
  ShroudClearingRange = 200.0
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 200.0
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 20
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
  End
  Locomotor = SET_NORMAL Wheels
End
Object TestShell
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Behavior = DumbProjectileBehavior ModuleTag_Dumb
    DetonateCallsKill = No
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = Sphere
  GeometryMajorRadius = 1.0
End
Locomotor Rocket
  Surfaces = AIR
  Speed = 150
  Acceleration = 600
  TurnRate = 360
  MaxThrustAngle = 45
  Appearance = THRUST
End
Object TestMissile
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Behavior = MissileAIUpdate ModuleTag_AI
    TryToFollowTarget = Yes
    FuelLifetime = 10000
    IgnitionDelay = 0
    InitialVelocity = 30
    DistanceToTravelBeforeTurning = 5
    DistanceToTargetForLock = 10
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL Rocket
  Geometry = Sphere
  GeometryMajorRadius = 1.0
End
Object PlaceMissile
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Behavior = MissileAIUpdate ModuleTag_AI
    TryToFollowTarget = No
    FuelLifetime = 10000
    IgnitionDelay = 0
    InitialVelocity = 30
    DistanceToTravelBeforeTurning = 5
    DistanceToTargetForLock = 10
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL Rocket
  Geometry = Sphere
  GeometryMajorRadius = 1.0
End
Weapon FlaredMissileGun
  AttackRange = 100.0
  PrimaryDamage = 30.0
  PrimaryDamageRadius = 5.0
  WeaponSpeed = 150.0
  DelayBetweenShots = 10000
  ProjectileObject = SmallMissile
  AntiAirborneVehicle = Yes
End
Object SmallMissile
  KindOf = PROJECTILE SMALL_MISSILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Behavior = MissileAIUpdate ModuleTag_AI
    TryToFollowTarget = Yes
    FuelLifetime = 10000
    IgnitionDelay = 0
    InitialVelocity = 30
    DistanceToTravelBeforeTurning = 5
    DistanceToTargetForLock = 10
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL Rocket
  Geometry = Sphere
  GeometryMajorRadius = 1.0
End
Object Flare
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1.0
    InitialHealth = 1.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 0.1
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Geometry = Sphere
  GeometryMajorRadius = 1.0
End
Object FlaredMissileTank
  ShroudClearingRange = 200.0
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 200.0
  WeaponSet
    Weapon = PRIMARY FlaredMissileGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 20
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
  End
  Locomotor = SET_NORMAL Spinner
End
Locomotor FlaredLegs
  Surfaces = GROUND
  Speed = 0
  AirborneTargetingHeight = -1
End
Object FlaredTarget
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL FlaredLegs
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
  End
  Behavior = CountermeasuresBehavior ModuleTag_Flares
    TriggeredBy = Upgrade_Boost
    FlareTemplateName = Flare
    VolleySize = 1
    NumberOfVolleys = 3
    DelayBetweenVolleys = 1000
    EvasionRate = 100%
    ReactionLaunchLatency = 100
    MissileDecoyDelay = 300
  End
End
Object MissileTank
  ShroudClearingRange = 200.0
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 200.0
  WeaponSet
    Weapon = PRIMARY MissileGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 20
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
  End
  Locomotor = SET_NORMAL Spinner
End
Weapon JammableMissileGun
  AttackRange = 100.0
  PrimaryDamage = 30.0
  PrimaryDamageRadius = 5.0
  WeaponSpeed = 150.0
  DelayBetweenShots = 10000
  ProjectileObject = JammableMissile
End
Object JammableMissile
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
    SubdualDamageCap = 200
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Behavior = MissileAIUpdate ModuleTag_AI
    TryToFollowTarget = Yes
    FuelLifetime = 10000
    IgnitionDelay = 0
    InitialVelocity = 30
    DistanceToTravelBeforeTurning = 5
    DistanceToTargetForLock = 10
    DistanceScatterWhenJammed = 75
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL Rocket
  Geometry = Sphere
  GeometryMajorRadius = 1.0
End
Object JammableMissileTank
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY JammableMissileGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
  End
  Locomotor = SET_NORMAL Spinner
End
Object PlaceMissileTank
  ShroudClearingRange = 200.0
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 200.0
  WeaponSet
    Weapon = PRIMARY PlaceMissileGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 20
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
  End
  Locomotor = SET_NORMAL Spinner
End
Object TestStream
  Behavior = ProjectileStreamUpdate ModuleTag_Stream
  End
End
Object StreamTank
  ShroudClearingRange = 200.0
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 200.0
  WeaponSet
    Weapon = PRIMARY StreamGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 20
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
  End
  Locomotor = SET_NORMAL Spinner
End
Object ShellTarget
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
End
Object ShellTank
  ShroudClearingRange = 200.0
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 200.0
  WeaponSet
    Weapon = PRIMARY ShellGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 20
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
  End
  Locomotor = SET_NORMAL Spinner
End
Object SlowShooter
  ShroudClearingRange = 200.0
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 200.0
  WeaponSet
    Weapon = PRIMARY SlowRifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 20
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
  End
  Locomotor = SET_NORMAL Spinner
End
Object Sneak
  ShroudClearingRange = 200.0
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 50.0
  Behavior = StealthUpdate ModuleTag_Stealth
    StealthDelay = 0
  End
End
Object BlindPicket
  ShroudClearingRange = 200.0
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 50.0
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 20
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
  End
  Locomotor = SET_NORMAL Spinner
End
Object DetectingPicket
  ShroudClearingRange = 200.0
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 50.0
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 20
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
  End
  Behavior = StealthDetectorUpdate ModuleTag_Detect
    DetectionRate = 100
  End
  Locomotor = SET_NORMAL Spinner
End
Object QuickGunTower
  ShroudClearingRange = 200.0
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 50.0
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 20
    Turret
      ControlledWeaponSlots = PRIMARY
      TurretTurnRate = 1800
      NaturalTurretAngle = 90
    End
  End
  Locomotor = SET_NORMAL Legs
End
Object SlowGunTower
  ShroudClearingRange = 200.0
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 50.0
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 20
    Turret
      ControlledWeaponSlots = PRIMARY
      TurretTurnRate = 1
      NaturalTurretAngle = 90
    End
  End
  Locomotor = SET_NORMAL Legs
End
Weapon LongRifle
  AttackRange = 60.0
  PrimaryDamage = 10.0
End
Object Sharpshooter
  ShroudClearingRange = 200.0
  KindOf = INFANTRY
  TransportSlotCount = 1
  VisionRange = 50.0
  WeaponSet
    Weapon = PRIMARY LongRifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 20
  End
  Locomotor = SET_NORMAL Legs
End
CommandButton Command_HuntRifle
  Command = FIRE_WEAPON
  WeaponSlot = SECONDARY
End
CommandButton Command_HuntStop
  Command = STOP
End
CommandButton Command_CombatDrop
  Command = COMBATDROP
End
CommandSet HunterSet
  1 = Command_HuntRifle
  2 = Command_HuntStop
End
Object Hunter
  ShroudClearingRange = 200.0
  KindOf = VEHICLE
  CommandSet = HunterSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 50.0
  WeaponSet
    Weapon = PRIMARY LongRifle
    Weapon = SECONDARY LongRifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = CommandButtonHuntUpdate ModuleTag_Hunt
  End
  Locomotor = SET_NORMAL Legs
End
Object OpenBus
  ShroudClearingRange = 200.0
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    PassengersAllowedToFire = Yes
    InitialPayload = Sharpshooter 1
  End
End
Object ClosedBus
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    InitialPayload = Sharpshooter 1
  End
End
Object Pacifist
  KindOf = INFANTRY
  VisionRange = 50.0
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 20
  End
  Locomotor = SET_NORMAL Legs
End
Object Outhouse
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Stash
  Behavior = SupplyWarehouseCreate ModuleTag_Create
  End
  Behavior = SupplyWarehouseDockUpdate ModuleTag_Dock
    NumberApproachPositions = 2
    StartingBoxes = 3
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 15.0
End
Object Depot
  Behavior = SupplyCenterCreate ModuleTag_Create
  End
  Behavior = SupplyCenterDockUpdate ModuleTag_Dock
    NumberApproachPositions = 2
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 15.0
End
Object Truck
  Behavior = SupplyTruckAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Chinook
  Behavior = ChinookAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Ghost
  Behavior = StealthUpdate ModuleTag_Stealth
    StealthDelay = 100
  End
End
Object Smuggler
  Behavior = StealthUpdate ModuleTag_Stealth
    StealthDelay = 100
    StealthForbiddenConditions = NO_BLACK_MARKET
    BlackMarketCheckDelay = 1000
  End
End
Object HealPad
  KindOf = HEAL_PAD STRUCTURE
  Behavior = HealContain ModuleTag_Contain
    TimeForFullHeal = 30
  End
  Geometry = BOX
  GeometryMajorRadius = 20.0
  GeometryMinorRadius = 20.0
End
Object HurtSoldier
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 50
  End
  Behavior = AutoFindHealingUpdate ModuleTag_Heal
    ScanRate = 100
    ScanRange = 300
    NeverHeal = 0.85
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Medic
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 50
  End
  Behavior = AutoFindHealingUpdate ModuleTag_Heal
    ScanRate = 100
    ScanRange = 300
    NeverHeal = 0.85
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Smokestack
  Behavior = BoneFXUpdate ModuleTag_BoneFX
    PristineFXList1 = bone:Chimney OnlyOnce:No 100 200 FXList:FX_Smoke
    PristineOCL2 = bone:Door OnlyOnce:Yes 1000 1000 OCL:OCL_Debris
  End
  Behavior = BoneFXDamage ModuleTag_BoneFXDamage
  End
End
Object Assault
  Behavior = AssaultTransportAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object AssaultLoaded
  Behavior = AssaultTransportAIUpdate ModuleTag_AI
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 4
    AllowInsideKindOf = INFANTRY
    InitialPayload = Rifleman 2
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object AssaultBay
  Behavior = AssaultTransportAIUpdate ModuleTag_AI
  End
  Behavior = HealContain ModuleTag_Contain
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Lifter
  KindOf = VEHICLE
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = ChinookAIUpdate ModuleTag_AI
    MaxBoxes = 2
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 300
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Airlifter
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = ChinookAIUpdate ModuleTag_AI
    MaxBoxes = 2
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 300
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Launcher
  KindOf = VEHICLE
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = DeployStyleAIUpdate ModuleTag_AI
    PackTime = 1000
    UnpackTime = 1000
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Rocketeer
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100000.0
    InitialHealth = 100000.0
  End
  VisionRange = 100.0
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = DeployStyleAIUpdate ModuleTag_AI
    PackTime = 1000
    UnpackTime = 1000
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Tomahawk
  Behavior = DeployStyleAIUpdate ModuleTag_AI
    PackTime = 1000
    UnpackTime = 1000
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Hacker
  Behavior = HackInternetAIUpdate ModuleTag_AI
    UnpackTime = 1000
    PackTime = 1000
    CashUpdateDelay = 1000
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Nest
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 3
    SpawnReplaceDelay = 1000
    SpawnTemplateName = Scout
  End
End
Object Site
  Scale = 1.0
  Draw = W3DModelDraw ModuleTag_Draw
    DefaultConditionState
      Model = SITE
    End
    ConditionState = AWAITING_CONSTRUCTION
      Model = NONE
    End
  End
  Behavior = SpawnPointProductionExitUpdate ModuleTag_Exit
    SpawnPointBoneName = SpawnPoint
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 3
    SpawnReplaceDelay = 1000
    SpawnTemplateName = Guard
  End
End
Object Guard
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = SlavedUpdate ModuleTag_Slaved
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object FleetingSite
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:0 Y:0 Z:0
    NaturalRallyPoint = X:10 Y:0 Z:0
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 3
    SpawnReplaceDelay = 1000
    SpawnTemplateName = Mayfly
  End
End
Object Mayfly
  Behavior = LifetimeUpdate ModuleTag_Life
    MinLifetime = 100
    MaxLifetime = 100
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10.0
    InitialHealth = 10.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object DoomedSite
  Scale = 1.0
  Draw = W3DModelDraw ModuleTag_Draw
    DefaultConditionState
      Model = SITE
    End
  End
  Behavior = SpawnPointProductionExitUpdate ModuleTag_Exit
    SpawnPointBoneName = SpawnPoint
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = Bound
    SpawnedRequireSpawner = Yes
  End
  Behavior = LifetimeUpdate ModuleTag_Life
    MinLifetime = 200
    MaxLifetime = 200
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10.0
    InitialHealth = 10.0
  End
End
Object Bound
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = SlavedUpdate ModuleTag_Slaved
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10.0
    InitialHealth = 10.0
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object ClearableMine
  KindOf = IMMOBILE MINE
  Behavior = MinefieldBehavior ModuleTag_Mine
    NumVirtualMines = 8
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 80.0
    InitialHealth = 80.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryHeight = 1.0
End
Object Sweeper
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 200.0
  WeaponSet
    Weapon = PRIMARY Sweep
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Tunnel
  Behavior = TunnelContain ModuleTag_Contain
    TimeForFullHeal = 5000
  End
End
Object Burrow
  Scale = 1.0
  Draw = W3DModelDraw ModuleTag_Draw
    DefaultConditionState
      Model = BURROW
    End
  End
  Behavior = TunnelContain ModuleTag_Contain
    DoorOpenTime = 3000
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 2
    SpawnReplaceDelay = 9999
    SpawnTemplateName = Mole
    OneShot = Yes
  End
End
Object Mole
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object GuardedBurrow
  Behavior = TunnelContain ModuleTag_Contain
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = Guard
    OneShot = Yes
  End
End
Object Terrorist
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = ConvertToCarBombCrateCollide ModuleTag_CarBomb
    RequiredKindOf = VEHICLE
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Jeep
  KindOf = VEHICLE
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Cargo
  KindOf = AIRCRAFT
  Behavior = DeliverPayloadAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Scanner
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = PRIMARY
      TurretTurnRate = 1800
      MinIdleScanAngle = 20
      MaxIdleScanAngle = 20
      MinIdleScanInterval = 0
      MaxIdleScanInterval = 0
      RecenterTime = 100
    End
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Medkit
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AutoHealBehavior ModuleTag_Heal
    StartsActive = Yes
    HealingAmount = 5
    HealingDelay = 1000
  End
End
Object HurtMedkit
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 50
  End
  Behavior = AutoHealBehavior ModuleTag_Heal
    StartsActive = Yes
    HealingAmount = 5
    HealingDelay = 1000
  End
End
Object DemoTrap
  WeaponSet
    Weapon = PRIMARY Gun
  End
  WeaponSet
    Conditions = VETERAN
    Weapon = PRIMARY Gun
    Weapon = SECONDARY Gun
    Weapon = TERTIARY Gun
  End
  Behavior = DemoTrapUpdate ModuleTag_Trap
    DefaultProximityMode = Yes
    DetonationWeaponSlot = PRIMARY
    ProximityModeWeaponSlot = SECONDARY
    ManualModeWeaponSlot = TERTIARY
    TriggerDetonationRange = 40.0
    ScanRate = 100
    AutoDetonationWithFriendsInvolved = Yes
  End
End
Object ManualTrap
  WeaponSet
    Weapon = PRIMARY Gun
  End
  WeaponSet
    Conditions = VETERAN
    Weapon = PRIMARY Gun
    Weapon = SECONDARY Gun
    Weapon = TERTIARY Gun
  End
  Behavior = DemoTrapUpdate ModuleTag_Trap
    DefaultProximityMode = No
    DetonationWeaponSlot = PRIMARY
    ProximityModeWeaponSlot = SECONDARY
    ManualModeWeaponSlot = TERTIARY
    TriggerDetonationRange = 40.0
    ScanRate = 100
    AutoDetonationWithFriendsInvolved = Yes
  End
End
Object Dish
  Behavior = RadarUpdate ModuleTag_RadarUpdate
    RadarExtendTime = 100
  End
End
Object Scan
  ShroudClearingRange = 100
  Behavior = DynamicShroudClearingRangeUpdate ModuleTag_Scan
    GrowDelay = 0
    GrowTime = 300
    ShrinkDelay = 600
    ShrinkTime = 300
    FinalVision = 20
  End
  Behavior = AssistedTargetingUpdate ModuleTag_Assist
  End
End
Object Airfield
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 2
    NumCols = 3
    HasRunways = Yes
    HealAmountPerSecond = 10
  End
End
Locomotor JetTaxi
  Surfaces = GROUND
  Appearance = TREADS
  Speed = 30
  Acceleration = 300
  Braking = 300
  TurnRate = 180
End
Object Fading
  Behavior = DeletionUpdate ModuleTag_Deletion
    MinLifetime = 100
    MaxLifetime = 100
  End
End
Object Raptor
  Behavior = JetAIUpdate ModuleTag_AI
    ReturnToBaseIdleTime = 1000
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Locomotor = SET_NORMAL Wing
  Locomotor = SET_TAXIING JetTaxi
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object AirStrip
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 2
    HasRunways = Yes
    HealAmountPerSecond = 30
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 10.0
End
Object Laser
  Behavior = PointDefenseLaserUpdate ModuleTag_Laser
    WeaponTemplate = Gun
    PrimaryTargetTypes = SMALL_MISSILE
    SecondaryTargetTypes = BALLISTIC_MISSILE
    ScanRate = 100
    ScanRange = 200
  End
End
Object Ambulance
  Behavior = CleanupHazardUpdate ModuleTag_Cleanup
    WeaponSlot = SECONDARY
    ScanRate = 100
    ScanRange = 200
  End
End
Object Sprayer
  WeaponSet
    Weapon = PRIMARY Gun
  End
  Behavior = FireOCLAfterWeaponCooldownUpdate ModuleTag_Spray
    WeaponSlot = SECONDARY
    MinShotsToCreateOCL = 0
  End
End
Object PrimarySprayer
  WeaponSet
    Weapon = PRIMARY Gun
  End
  Behavior = FireOCLAfterWeaponCooldownUpdate ModuleTag_Spray
    WeaponSlot = PRIMARY
    MinShotsToCreateOCL = 2
  End
End
Object HackVan
  Behavior = InternetHackContain ModuleTag_Contain
    Slots = 2
  End
End
Object Buoy
  Behavior = FloatUpdate ModuleTag_Float
    Enabled = Yes
  End
End
Object Wreck
  Behavior = FloatUpdate ModuleTag_Float
  End
End
Object Burner
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = FireWeaponWhenDamagedBehavior ModuleTag_Fire
    StartsActive = Yes
    ContinuousWeaponDamaged = Gun
  End
End
Object HurtBurner
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 40
  End
  Behavior = FireWeaponWhenDamagedBehavior ModuleTag_Fire
    StartsActive = Yes
    ContinuousWeaponDamaged = Gun
  End
End
Object Spectre
  Behavior = SpectreGunshipDeploymentUpdate ModuleTag_Deploy
  End
End
Object Lookout
  VisionRange = 100
  Behavior = EnemyNearUpdate ModuleTag_Near
    ScanDelayTime = 100
  End
End
Object Detector
  VisionRange = 100
  Behavior = StealthDetectorUpdate ModuleTag_Detect
    DetectionRate = 500
  End
End
Object Span
  Behavior = BridgeBehavior ModuleTag_Bridge
  End
End
Object Bike
  Behavior = RiderChangeContain ModuleTag_Contain
    Slots = 1
  End
End
Object Humvee
  Behavior = TransportContain ModuleTag_Contain
    Slots = 5
  End
End
Object Flares
  Behavior = CountermeasuresBehavior ModuleTag_Flares
    TriggeredBy = Upgrade_Boost
    VolleySize = 2
    NumberOfVolleys = 3
  End
End
Object Scout
  KindOf = CAN_BE_REPULSED
  VisionRange = 100
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Soldier
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = PRIMARY
      NaturalTurretAngle = 90
      MinIdleScanInterval = 1000
      MaxIdleScanInterval = 2000
    End
    AltTurret
      ControlledWeaponSlots = SECONDARY
      InitiallyDisabled = Yes
    End
  End
  Locomotor = SET_NORMAL Feet None Hover
  Locomotor = SET_FREEFALL Feet
End
Object Statue
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL None
End
Object Idle
  Behavior = WanderAIUpdate ModuleTag_AI
  End
End
Object Jet
  Behavior = JetAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL Hover
  Locomotor = SET_TAXIING Feet
End
Object Paratrooper
  Behavior = MobMemberSlavedUpdate ModuleTag_Mob
  End
  Behavior = ParachuteContain ModuleTag_Chute
    PitchRateMax = 30
    RollRateMax = 15
  End
  Behavior = EMPUpdate ModuleTag_EMP
    Lifetime = 1000
    StartFadeTime = 500
    StartScale = 2
    TargetScaleMin = 3
    TargetScaleMax = 5
  End
End
Object Healer
  Geometry = BOX
  GeometryMinorRadius = 12
  Behavior = AutoHealBehavior ModuleTag_Heal
    StartsActive = Yes
    HealingDelay = 1000
  End
  Behavior = AutoHealBehavior ModuleTag_Idle
  End
  Behavior = HordeUpdate ModuleTag_Horde
    UpdateRate = 500
  End
  Behavior = StealthDetectorUpdate ModuleTag_Detector
    DetectionRate = 900
  End
  Behavior = StealthDetectorUpdate ModuleTag_Off
    InitiallyDisabled = Yes
  End
  Behavior = EnemyNearUpdate ModuleTag_Near
    ScanDelayTime = 2000
  End
  Behavior = CheckpointUpdate ModuleTag_Checkpoint
  End
End
Object Scheduled
  Behavior = LifetimeUpdate ModuleTag_Life
    MinLifetime = 1000
    MaxLifetime = 2000
  End
  Behavior = DeletionUpdate ModuleTag_Delete
    MinLifetime = 0
    MaxLifetime = 0
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    StealthDelay = 100
  End
  Behavior = StealthUpdate ModuleTag_Granted
    GrantedBySpecialPower = Yes
    InnateStealth = No
  End
  Behavior = FireWeaponWhenDamagedBehavior ModuleTag_Continuous
    StartsActive = Yes
    ContinuousWeaponPristine = Gun
  End
  Behavior = FireWeaponWhenDamagedBehavior ModuleTag_Reaction
    StartsActive = Yes
    ReactionWeaponPristine = Gun
  End
  Behavior = MinefieldBehavior ModuleTag_Mine
  End
  Behavior = FlammableUpdate ModuleTag_Flammable
  End
  Behavior = BaseRegenerateUpdate ModuleTag_Regen
  End
  Behavior = HelicopterSlowDeathBehavior ModuleTag_Death
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
  End
End
Object FieldMine
  KindOf = STICK_TO_TERRAIN_SLOPE IMMOBILE MINE
  Behavior = MinefieldBehavior ModuleTag_Mine
    NumVirtualMines = 8
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 30.0
  GeometryHeight = 1.0
End
Object Minelayer
  KindOf = STRUCTURE IMMOBILE
  Behavior = GenerateMinefieldBehavior ModuleTag_Field
    TriggeredBy = Upgrade_Mines
    MineName = FieldMine
    SmartBorder = Yes
    AlwaysCircular = Yes
    Upgradable = Yes
    RandomJitter = 10%
  End
  Geometry = BOX
  GeometryMajorRadius = 30.0
  GeometryMinorRadius = 40.0
  GeometryHeight = 10.0
End
Object TechHut
  KindOf = STRUCTURE
  Behavior = TechBuildingBehavior ModuleTag_Tech
    PulseFX = FX_Nothing
    PulseFXRate = 500
  End
End
Object Trap
  Behavior = DemoTrapUpdate ModuleTag_Trap
  End
End
Object Minefield
  Behavior = GenerateMinefieldBehavior ModuleTag_Field
    TriggeredBy = Upgrade_Mines
    MineName = FieldMine
    SmartBorder = Yes
    Upgradable = Yes
  End
End
Upgrade Upgrade_Mines
  Type = OBJECT
End
Upgrade Upgrade_Cost
  Type = OBJECT
End
Upgrade Upgrade_Radar
End
Upgrade Upgrade_Other
End
Object BadUpgrade
  Behavior = CostModifierUpgrade ModuleTag_Cost
    TriggeredBy = Upgrade_Missing
  End
End
Object Refinery
  Behavior = GrantUpgradeCreate ModuleTag_GrantCost
    UpgradeToGrant = Upgrade_Cost
  End
  Behavior = GrantUpgradeCreate ModuleTag_GrantRadar
    UpgradeToGrant = Upgrade_Radar
    ExemptStatus = UNDER_CONSTRUCTION
  End
  Behavior = AutoHealBehavior ModuleTag_Heal
    TriggeredBy = Upgrade_Cost
  End
  Behavior = CostModifierUpgrade ModuleTag_Cost
    TriggeredBy = Upgrade_Cost
    EffectKindOf = INFANTRY
    Percentage = -10%
  End
  Behavior = CostModifierUpgrade ModuleTag_SameCost
    TriggeredBy = Upgrade_Cost
    EffectKindOf = INFANTRY
    Percentage = -10%
  End
  Behavior = RadarUpgrade ModuleTag_Radar
    TriggeredBy = Upgrade_Radar
    DisableProof = Yes
  End
  Behavior = RadarUpdate ModuleTag_RadarUpdate
    RadarExtendTime = 1000
  End
  Behavior = CommandSetUpgrade ModuleTag_Both
    TriggeredBy = Upgrade_Cost Upgrade_Radar
    RequiresAllTriggers = Yes
    ConflictsWith = Upgrade_Other
    CommandSet = Both
  End
  Behavior = CommandSetUpgrade ModuleTag_Commands
    TriggeredBy = Upgrade_Cost
    CommandSet = Plain
    CommandSetAlt = Fancy
    TriggerAlt = Upgrade_Radar
  End
End
Object Recruit
  IsTrainable = Yes
  ExperienceRequired = 0 50 100 200
  Behavior = AutoHealBehavior ModuleTag_Heal
    TriggeredBy = Upgrade_Veterancy_VETERAN
  End
  Behavior = VeterancyGainCreate ModuleTag_Heroic
    StartingLevel = HEROIC
    ScienceRequired = SCIENCE_Lacking
  End
  Behavior = VeterancyGainCreate ModuleTag_Elite
    StartingLevel = ELITE
  End
  Behavior = VeterancyGainCreate ModuleTag_Regular
    StartingLevel = REGULAR
  End
End
Object Bunker
  KindOf = STRUCTURE SELECTABLE
  IsTrainable = Yes
  ExperienceRequired = 0 50 100 200
  Body = StructureBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = GrantUpgradeCreate ModuleTag_GrantRadar
    UpgradeToGrant = Upgrade_Radar
    ExemptStatus = UNDER_CONSTRUCTION
  End
  Behavior = RadarUpgrade ModuleTag_Radar
    TriggeredBy = Upgrade_Radar
  End
End
Object Ruin
  KindOf = STRUCTURE
  Geometry = BOX
  GeometryHeight = 30
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 0
  End
End
Object Hero
  IsTrainable = Yes
  ExperienceRequired = 0 50 100 200
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Feet
  Locomotor = SET_NORMAL_UPGRADED Hover Feet
  Behavior = LocomotorSetUpgrade ModuleTag_Fast
    TriggeredBy = Upgrade_Veterancy_ELITE
  End
  Behavior = WeaponSetUpgrade ModuleTag_Guns
    TriggeredBy = Upgrade_Veterancy_ELITE
  End
  Behavior = VeterancyGainCreate ModuleTag_Elite
    StartingLevel = ELITE
  End
End
Object Turret
  KindOf = PORTABLE_STRUCTURE SELECTABLE
  TransportSlotCount = 1
  Behavior = AIUpdateInterface ModuleTag_AI
  End
End
Object Avenger
  Scale = 1.0
  Draw = W3DModelDraw ModuleTag_Draw
    DefaultConditionState
      Model = TANK
    End
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PayloadTemplateName = Turret
  End
End
Object Crawler
  Behavior = TransportContain ModuleTag_Contain
    Slots = 3
    AllowInsideKindOf = INFANTRY
    InitialPayload = Rifleman 3
    ArmedRidersUpgradeMyWeaponSet = Yes
  End
End
Object Rifleman
  KindOf = INFANTRY
  TransportSlotCount = 2
  WeaponSet
    Weapon = PRIMARY Knife
    Weapon = SECONDARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
End
Object RiderBike
  Behavior = RiderChangeContain ModuleTag_Contain
    Rider1 = Rifleman RIDER1 WEAPON_RIDER1 STATUS_RIDER1 BikeCommandSet SET_TAXIING
    Slots = 1
    AllowInsideKindOf = INFANTRY
    InitialPayload = Rifleman 2
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Feet
  Locomotor = SET_TAXIING Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
End
Object Carrier
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PayloadTemplateName = Turret Missing Unarmed Turret
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
End
Object Untrained
  Behavior = VeterancyGainCreate ModuleTag_Elite
    StartingLevel = ELITE
  End
End
Object BadDeath
  Behavior = SlowDeathBehavior ModuleTag_Death
    ProbabilityModifier = 0
  End
End
";

fn kinds(object: &Object) -> Vec<ModuleKind> {
    object.modules.iter().map(|m| m.kind).collect()
}

fn helpers(names: &[Helper]) -> Vec<ModuleKind> {
    names.iter().map(|&h| ModuleKind::Helper(h)).collect()
}

/// The schedule as (frame, phase).
fn schedule(object: &Object, module: usize) -> Option<(u32, u32)> {
    let update = object.modules[module].update?;
    Some((update.next_call_frame(), update.phase()))
}

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// A new game with a neutral player and `Player_1` (observing when
/// `observer`), both America.
fn new_game(observer: bool) -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    sides.validate_sides(&mut keys).unwrap();
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    players.players[1].observer = observer;
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

#[test]
fn new_object_follows_the_original() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = |name: &[u8]| data.things.find_index(name).unwrap();
    let (rock, tank, unarmed) = (template(b"Rock"), template(b"Tank"), template(b"Unarmed"));
    let neutral = players.players[0].default_team.unwrap();
    let player = players.players[1].default_team.unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(0);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: true,
        frame: 7,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let a = new_object(&mut list, &mut ctx, rock, None, 0).unwrap();
    let b = new_object(&mut list, &mut ctx, tank, Some(player), 1 << 3).unwrap();
    let c = new_object(&mut list, &mut ctx, unarmed, Some(player), 0).unwrap();
    assert_eq!((a, b, c), (0, 1, 2));

    let rock = &list.objects[a];
    assert_eq!((rock.id, rock.team), (1, neutral));
    assert_eq!(rock.original_team_name, b"team");
    assert_eq!(
        kinds(rock),
        [
            ModuleKind::Helper(Helper::SpecialModelCondition),
            ModuleKind::Behavior(0)
        ]
    );
    assert_eq!((rock.layer, rock.status), (LAYER_GROUND, 0));
    assert_eq!(rock.construction_percent, CONSTRUCTION_COMPLETE);
    assert!(!rock.is_selectable && rock.is_receiving_difficulty_bonus);
    assert_eq!((rock.veterancy_level, rock.experience), (0, 0));
    // The default occlusion delay of three seconds.
    assert_eq!(rock.safe_occlusion_frame, 97);
    // `Thing::Thing` makes the transform the identity, whose m01 is +0;
    // `setOrientation(0)` would build -0 there.
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0f32]];
    assert_eq!(
        rock.rotation.map(|r| r.map(|row| row.map(f32::to_bits))),
        Some(identity.map(|row| row.map(f32::to_bits)))
    );

    let tank = &list.objects[b];
    assert_eq!((tank.id, tank.team, tank.status), (2, player, 1 << 3));
    assert_eq!(tank.original_team_name, b"teamPlayer_1");
    let mut expected = helpers(&[
        Helper::SpecialModelCondition,
        Helper::StatusDamage,
        Helper::SubdualDamage,
        Helper::Repulsor,
        Helper::Defection,
        Helper::WeaponStatus,
        Helper::FiringTracker,
        Helper::TempWeaponBonus,
    ]);
    expected.extend([ModuleKind::Behavior(0), ModuleKind::Behavior(1)]);
    assert_eq!(kinds(tank), expected);
    // Helpers sleep forever in the normal phase of `ObjectHelper`, except
    // the weapon status helper, awake next frame in its final phase, and
    // the firing tracker, asleep in its own final phase. The body is no
    // update module; physics wakes next frame in the physics phase
    // (`PhysicsBehavior`'s constructor's `setWakeFrame(..., UPDATE_SLEEP_NONE)`,
    // `reference/ea-PhysicsUpdate.cpp:72,234-236`).
    let (forever, normal, last) = (
        UPDATE_SLEEP_FOREVER,
        Phase::Normal as u32,
        Phase::Final as u32,
    );
    let schedules: Vec<_> = (0..tank.modules.len()).map(|m| schedule(tank, m)).collect();
    assert_eq!(
        schedules,
        [
            Some((forever, normal)),
            Some((forever, normal)),
            Some((forever, normal)),
            Some((forever, normal)),
            Some((forever, normal)),
            Some((8, last)),
            Some((forever, last)),
            Some((forever, normal)),
            None,
            Some((8, Phase::Physics as u32)),
        ]
    );
    assert!(tank.is_selectable);
    // The player produces tanks as veterans, with a veteran's minimum
    // experience.
    assert_eq!((tank.veterancy_level, tank.experience), (1, 50));
    // A shroud clearing range of -1 (the default) is the vision range.
    assert_eq!(
        (tank.vision_range, tank.shroud_clearing_range),
        (150.0, 150.0)
    );
    assert_eq!(tank.safe_occlusion_frame, 37);

    let unarmed = &list.objects[c];
    assert_eq!(unarmed.shroud_clearing_range, 300.0);
    // `Weapon = PRIMARY None` is no weapon.
    assert_eq!(
        kinds(unarmed),
        helpers(&[
            Helper::SpecialModelCondition,
            Helper::StatusDamage,
            Helper::SubdualDamage,
            Helper::Defection,
        ])
    );

    assert_eq!(teams.teams[player].members, [2, 1]);
    assert_eq!(teams.teams[neutral].members, [0]);
    assert_eq!(list.find(2), Some(1));
    assert_eq!(list.find(4), None);
    let ids: Vec<_> = list.iter_list().map(|o| o.id).collect();
    assert_eq!(ids, [3, 2, 1]);
    assert_eq!(list.next_id, 4);
}

#[test]
fn build_variations_are_picked_with_the_logic_random_stream() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let varied = data.things.find_index(b"Varied").unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(42);
    let mut expected = random.clone();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    for _ in 0..20 {
        let index = new_object(&mut list, &mut ctx, varied, None, 0).unwrap();
        // A pick naming no template keeps the template asked for.
        let name: &[u8] = match expected.inclusive_i32(0, 2) {
            0 => b"Tank",
            1 => b"Varied",
            _ => b"Unarmed",
        };
        let made = &data.things.templates[list.objects[index].template];
        assert_eq!(made.name, name);
    }
    assert_eq!(random, expected);
}

#[test]
fn objects_of_an_inactive_player_are_neutral() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(true);
    let tank = data.things.find_index(b"Tank").unwrap();
    let neutral = players.players[0].default_team.unwrap();
    let player = players.players[1].default_team;
    let mut list = ObjectList::default();
    let mut random = Random::new(0);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let index = new_object(&mut list, &mut ctx, tank, player, 0).unwrap();
    let object = &list.objects[index];
    assert_eq!(object.team, neutral);
    assert_eq!(object.original_team_name, b"team");
    // The level is the neutral player's, which has none for tanks.
    assert_eq!(object.veterancy_level, 0);
    assert!(!kinds(object).contains(&ModuleKind::Helper(Helper::Repulsor)));
}

#[test]
fn ported_constructors_draw_from_the_logic_random_stream_in_module_order() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let healer = data.things.find_index(b"Healer").unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(7);
    let mut expected = random.clone();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let index = new_object(&mut list, &mut ctx, healer, None, 0).unwrap();
    let healer = &list.objects[index];
    // After the four helpers of an unarmed object with a body.
    let first = 4;
    let heal = expected.inclusive_i32(1, 30) as u32;
    let horde = expected.inclusive_i32(1, 15) as u32;
    let detector = expected.inclusive_i32(1, 27) as u32;
    let near = expected.inclusive_i32(0, 60) as u32;
    let checkpoint = expected.inclusive_i32(0, 30) as u32;
    assert_eq!(random, expected);

    let normal = Phase::Normal as u32;
    // A first heal on frame 1 is the frame its upgrade already woke it
    // for; a module that set no frame wakes on frame 1 when registered.
    let schedules: Vec<_> = (first..first + 7).map(|m| schedule(healer, m)).collect();
    assert_eq!(
        schedules,
        [
            Some((heal, normal)),
            Some((UPDATE_SLEEP_FOREVER, normal)),
            Some((horde, normal)),
            Some((detector, normal)),
            Some((UPDATE_SLEEP_FOREVER, normal)),
            Some((1, normal)),
            Some((1, normal)),
        ]
    );
    let states: Vec<_> = healer.modules[first..]
        .iter()
        .map(|m| m.state.clone())
        .collect();
    // The active one gave itself its upgrade.
    let executed = |m: usize| healer.modules[m].upgrade.as_ref().map(|u| u.executed);
    assert_eq!(
        (executed(first), executed(first + 1)),
        (Some(true), Some(false))
    );
    assert_eq!(
        states,
        [
            ModuleState::AutoHeal {
                soonest_heal_frame: 0,
                stopped: false,
            },
            ModuleState::AutoHeal {
                soonest_heal_frame: 0,
                stopped: false,
            },
            ModuleState::Horde {
                in_horde: false,
                has_flag: false,
                last_horde_refresh_frame: 0,
                true_horde_member: false
            },
            ModuleState::StealthDetector { enabled: true },
            ModuleState::StealthDetector { enabled: false },
            ModuleState::EnemyNear {
                enemy_near: false,
                enemy_scan_delay: near
            },
            ModuleState::Checkpoint {
                ally_near: false,
                enemy_near: false,
                enemy_scan_delay: checkpoint,
                max_minor_radius: 12.0
            },
        ]
    );
}

#[test]
fn registered_update_modules_form_the_sleepy_heap() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let names: [&[u8]; 4] = [b"Healer", b"Tank", b"Rock", b"Healer"];
    let mut list = ObjectList::default();
    let mut random = Random::new(3);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    for name in names {
        let template = data.things.find_index(name).unwrap();
        new_object(&mut list, &mut ctx, template, None, 0).unwrap();
    }
    let heap = &list.sleepy_updates.heap;
    let count: usize = list
        .objects
        .iter()
        .map(|o| o.modules.iter().filter(|m| m.update.is_some()).count())
        .sum();
    assert_eq!(heap.len(), count);
    let priority = |i: usize| {
        let at = heap[i];
        let update = list.objects[at.object].modules[at.module].update.unwrap();
        assert_eq!(update.index_in_logic, i as i32);
        update.next_call_frame_and_phase
    };
    for i in 1..heap.len() {
        assert!(priority((i - 1) / 2) <= priority(i), "heap order at {i}");
    }
    // The soonest is a module waking on frame 1 in the earliest phase.
    assert_eq!(priority(0) >> 2, 1);
}

fn ai(object: &Object, module: usize) -> &AiState {
    match &object.modules[module].state {
        ModuleState::Ai(state) => state,
        state => panic!("not an AI module: {state:?}"),
    }
}

#[test]
fn ai_modules_make_turrets_and_the_normal_locomotors() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let mut list = ObjectList::default();
    let mut random = Random::new(11);
    let mut expected = random.clone();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let mut made = Vec::new();
    for name in [&b"Soldier"[..], b"Statue", b"Idle"] {
        let template = data.things.find_index(name).unwrap();
        made.push(new_object(&mut list, &mut ctx, template, None, 0).unwrap());
    }
    // The main turret's idle scan, the alternate's (both bounds the
    // default), then each normal locomotor's three draws.
    let scan = expected.inclusive_i32(30, 60) as u32;
    let alt_scan = expected.inclusive_i32(9_999_999, 9_999_999) as u32;
    let pi = std::f32::consts::PI;
    let mut draws = Vec::new();
    for length in [1.0f32, 2.0] {
        let angle = expected.real_f32(-pi / 6.0, pi / 6.0);
        let increment = (pi / 40.0) * (expected.real_f32(0.8, 1.2) / length);
        let increasing = expected.inclusive_i32(0, 1) != 0;
        draws.push((angle, increment, increasing));
    }
    // Then each AIStateMachine's construction defines the attack-move and
    // attack-follow waypoint states, whose own machines draw three idle
    // offsets, before the main machine enters the idle state and draws a
    // fourth (`reference/ea-AIStates.cpp:690-696`, `:1328`,
    // `:3518-3519`, `:4373-4374`); the statue and the wanderer draw only
    // those.
    let offsets = [0; 3].map(|_| {
        let attack_move = expected.inclusive_i32(0, 60) as u16;
        let follow_team = expected.inclusive_i32(0, 60) as u16;
        let follow_individuals = expected.inclusive_i32(0, 60) as u16;
        let idle = expected.inclusive_i32(0, 60) as u16;
        (attack_move, follow_team, follow_individuals, idle)
    });
    assert_eq!(random, expected);
    for (&object, &(attack_move, follow_team, follow_individuals, idle)) in
        made.iter().zip(&offsets)
    {
        let state = ai(&list.objects[object], 4);
        let machine = state.machine.as_ref().unwrap();
        assert_eq!(machine.attack_move_idle_sleep_offset, attack_move);
        assert_eq!(machine.attack_follow_team_idle_sleep_offset, follow_team);
        assert_eq!(
            machine.attack_follow_individuals_idle_sleep_offset,
            follow_individuals
        );
        assert_eq!(machine.idle_initial_sleep_offset, idle);
        assert!(machine.idle_inited && state.randomly_offset_mood_check);
    }

    // Four helpers, then the AI module.
    let soldier = &list.objects[made[0]];
    let state = ai(soldier, 4);
    let [Some(main), Some(alt)] = &state.turrets else {
        panic!("two turrets");
    };
    assert_eq!(main.next_idle_scan, scan);
    assert!(main.enabled && (main.angle - pi / 2.0).abs() < 1e-6);
    assert_eq!(alt.next_idle_scan, alt_scan);
    assert!(!alt.enabled);
    assert_eq!(state.current_locomotor_set, Some(0));
    let set = &state.locomotor_set;
    assert_eq!(set.locomotors.len(), 2);
    // GROUND | WATER | AIR (CLIFF lies between).
    assert_eq!(set.valid_surfaces, 0b1011);
    assert!(!set.downhill_only);
    for (locomotor, &(angle, increment, increasing)) in set.locomotors.iter().zip(&draws) {
        assert_eq!(locomotor.angle_offset.to_bits(), angle.to_bits());
        assert_eq!(locomotor.offset_increment.to_bits(), increment.to_bits());
        assert_eq!(locomotor.flags & OFFSET_INCREASING != 0, increasing);
        assert_eq!(
            (locomotor.max_speed, locomotor.braking_factor),
            (BIGNUM, 1.0)
        );
        assert_eq!(locomotor.donut_timer, 75);
    }
    let feet = &set.locomotors[0];
    assert_ne!(feet.flags & IS_CLOSE_ENOUGH_DIST_3D, 0);
    assert_eq!(feet.preferred_height, 3.0);
    assert_eq!(set.locomotors[1].flags & IS_CLOSE_ENOUGH_DIST_3D, 0);
    // The AI module wakes next frame in the initial phase.
    assert_eq!(schedule(soldier, 4), Some((1, Phase::Initial as u32)));

    // A normal set of only `None` is chosen, empty; no set is none.
    let statue = ai(&list.objects[made[1]], 4);
    assert_eq!(statue.current_locomotor_set, Some(0));
    assert!(statue.locomotor_set.locomotors.is_empty());
    let idle = ai(&list.objects[made[2]], 4);
    assert_eq!(idle.current_locomotor_set, None);
    assert_eq!(idle.turrets, [None, None]);
}

#[test]
fn mob_parachute_and_emp_constructors_draw_and_change_the_object() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = data.things.find_index(b"Paratrooper").unwrap();
    let chute = &data.things.templates[template].behavior_modules[1];
    let (pitch_max, roll_max) = match &data.things.module_data[chute.data].data {
        iron_dunes_data::module::ModuleData::ParachuteContain(d) => {
            (d.pitch_rate_max, d.roll_rate_max)
        }
        _ => unreachable!(),
    };
    let mut list = ObjectList::default();
    let mut random = Random::new(5);
    let mut expected = random.clone();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 4,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let index = new_object(&mut list, &mut ctx, template, None, 0).unwrap();
    let wait = expected.inclusive_i32(0, 20);
    let color = [0; 3].map(|_| expected.real_f32(0.2, 0.4));
    let pitch = expected.real_f32(-pitch_max, pitch_max);
    let roll = expected.real_f32(-roll_max, roll_max);
    let scale = expected.real_f32(3.0, 5.0);
    let pi = std::f32::consts::PI;
    let angle = expected.real_f32(-pi, pi);
    assert_eq!(random, expected);

    let object = &list.objects[index];
    let first = 4;
    assert_eq!(
        object.modules[first].state,
        ModuleState::MobMemberSlaved {
            frames_to_wait: wait,
            personal_color: color,
            is_self_tasking: false,
            catch_up_crisis_timer: 0,
            slaver: iron_dunes_logic::object::INVALID_ID,
            primary_victim: iron_dunes_logic::object::INVALID_ID,
        }
    );
    assert_eq!(
        object.modules[first + 1].state,
        ModuleState::ParachuteContain(Box::new(iron_dunes_logic::parachute::Parachute::new(
            pitch, roll
        )))
    );
    // 30 frames of life and 15 to the fade, from frame 4.
    assert_eq!(
        object.modules[first + 2].state,
        ModuleState::Emp {
            current_scale: 2.0,
            die_frame: 34,
            tint_env_play_frame: 19,
            tint_env_fade_frames: 15,
            target_scale: scale
        }
    );
    // PARACHUTING, and the EMP's orientation, already within -PI..PI.
    assert_eq!(object.status, 1 << 8);
    assert_eq!(object.orientation.to_bits(), angle.to_bits());
}

#[test]
fn constructors_set_wake_frames_and_lifetimes_draw() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = |name: &[u8]| data.things.find_index(name).unwrap();
    let (scheduled, bad) = (template(b"Scheduled"), template(b"BadDeath"));
    let mut list = ObjectList::default();
    let mut random = Random::new(9);
    let mut expected = random.clone();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 4,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let index = new_object(&mut list, &mut ctx, scheduled, None, 0).unwrap();
    // Lifetimes of 30 to 60 frames, then a deletion drawn from 0 to 0,
    // which waits a frame.
    let life = expected.inclusive_i32(30, 60) as u32;
    assert_eq!(expected.inclusive_i32(0, 0), 0);
    assert_eq!(*ctx.random, expected);

    let object = &list.objects[index];
    let first = 4;
    let normal = Phase::Normal as u32;
    let (next, never) = (Some((5, normal)), Some((UPDATE_SLEEP_FOREVER, normal)));
    let wakes: Vec<_> = (first..object.modules.len())
        .map(|m| schedule(object, m))
        .collect();
    assert_eq!(
        wakes,
        [
            Some((4 + life, normal)),
            Some((5, normal)),
            next,
            never,
            next,
            never,
            next,
            never,
            never,
            never,
            Some((5, Phase::Physics as u32)),
        ]
    );
    assert_eq!(
        object.modules[first].state,
        ModuleState::Lifetime {
            die_frame: 4 + life
        }
    );
    assert_eq!(
        object.modules[first + 1].state,
        ModuleState::Deletion { die_frame: 5 }
    );
    assert_eq!(
        object.modules[first + 2].state,
        ModuleState::Stealth {
            stealth_allowed_frame: 7,
            enabled: true,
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
    );
    assert!(matches!(
        object.modules[first + 5].state,
        ModuleState::FireWhenDamaged { .. }
    ));
    assert!(object.modules[first + 5].upgrade.as_ref().unwrap().executed);
    let ModuleState::Minefield(mine) = &object.modules[first + 6].state else {
        panic!("a MinefieldBehavior");
    };
    assert_eq!(
        (mine.virtual_mines_remaining, mine.scoot_frames_left),
        (1, 0)
    );
    // Physics starts at rest with the data's mass and collide force.
    let ModuleState::Physics(physics) = &object.modules[first + 10].state else {
        panic!("a PhysicsBehavior");
    };
    assert_eq!((physics.mass, physics.flags), (1.0, 0x20));
    // CAN_STEALTH from the innate stealth, NO_ATTACK_FROM_AI from the mine.
    assert_eq!(object.status, 1 << 18 | 1 << 26);

    let error = new_object(&mut list, &mut ctx, bad, None, 0).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}

#[test]
fn a_jet_taxis_once_its_ai_enters_the_idle_state() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = data.things.find_index(b"Jet").unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(3);
    let mut expected = random.clone();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 3,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 10,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let index = new_object(&mut list, &mut ctx, template, None, 0).unwrap();
    // The normal (hover) locomotor, then the AI machine's four idle offsets
    // (the three attack-move sub-machines', then its own), then the taxiing
    // (feet) locomotor.
    let pi = std::f32::consts::PI;
    let locomotor = |expected: &mut Random| {
        expected.real_f32(-pi / 6.0, pi / 6.0);
        expected.real_f32(0.8, 1.2);
        expected.inclusive_i32(0, 1);
    };
    locomotor(&mut expected);
    let attack_move = expected.inclusive_i32(0, 60) as u16;
    let follow_team = expected.inclusive_i32(0, 60) as u16;
    let follow_individuals = expected.inclusive_i32(0, 60) as u16;
    let offset = expected.inclusive_i32(0, 60) as u16;
    locomotor(&mut expected);
    assert_eq!(random, expected);

    let state = ai(&list.objects[index], 4);
    assert_eq!(state.current_locomotor_set, Some(5));
    assert_eq!(state.locomotor_set.locomotors.len(), 1);
    // GROUND only: the hover surfaces were cleared with the normal set.
    assert_eq!(state.locomotor_set.valid_surfaces, 0b1);
    assert_eq!(state.locomotor_set.locomotors[0].donut_timer, 78);
    let machine = state.machine.as_ref().unwrap();
    assert_eq!(machine.attack_move_idle_sleep_offset, attack_move);
    assert_eq!(machine.attack_follow_team_idle_sleep_offset, follow_team);
    assert_eq!(
        machine.attack_follow_individuals_idle_sleep_offset,
        follow_individuals
    );
    assert_eq!(machine.idle_initial_sleep_offset, offset);
    assert_eq!(state.next_mood_check_time, 13);
}

#[test]
fn granted_upgrades_reach_the_upgrade_modules() {
    use iron_dunes_logic::upgrade::on_build_complete;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = data.things.find_index(b"Refinery").unwrap();
    let player = players.players[1].default_team.unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 2,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let index = new_object(&mut list, &mut ctx, template, Some(player), 0).unwrap();
    // onCreate grants the player upgrade (the module is exempt while under
    // construction, and this object is not); the radar extends 30 frames
    // from now. The rest wait to be built.
    let object = &list.objects[index];
    let executed: Vec<_> = object.modules[4..]
        .iter()
        .map(|m| m.upgrade.as_ref().map(|u| u.executed))
        .collect();
    assert_eq!(
        executed,
        [
            None,
            None,
            Some(false),
            Some(false),
            Some(false),
            Some(true),
            None,
            Some(false),
            Some(false)
        ]
    );
    assert_eq!(
        (
            ctx.players.players[1].radar_count,
            ctx.players.players[1].disable_proof_radar_count
        ),
        (1, 1)
    );
    assert_eq!(
        object.modules[10].state,
        ModuleState::Radar {
            radar_active: true,
            extend_done_frame: 32,
            extend_complete: false
        }
    );
    // The auto heal sleeps until upgraded.
    assert_eq!(schedule(object, 6), Some((UPDATE_SLEEP_FOREVER, 2)));

    // Built: the object upgrade runs the rest; the second grant had run.
    on_build_complete(&mut list, index, &mut ctx).unwrap();
    let object = &list.objects[index];
    assert!(object.modules[4..]
        .iter()
        .all(|m| m.upgrade.as_ref().is_none_or(|u| u.executed)));
    let changes = &ctx.players.players[1].kind_of_production_cost_changes;
    assert_eq!(changes.len(), 1);
    assert_eq!(
        (changes[0].percent, changes[0].ref_count),
        (-10.0 * 0.01, 2)
    );
    // The radar upgrade is complete for the player, so the alternate set.
    assert_eq!(object.command_set_override, b"Fancy");
    // Both triggers, no conflict: the first command set upgrade ran too,
    // before the last replaced its set.
    assert!(object.modules[11].upgrade.as_ref().unwrap().executed);
    // The auto heal, already listed, wakes next frame.
    assert_eq!(schedule(object, 6), Some((3, 2)));
    let radar = &ctx.players.players[1].upgrades;
    assert_eq!(radar.len(), 1);

    // Upgrade modules ask for their masks as the object is made.
    let bad = data.things.find_index(b"BadUpgrade").unwrap();
    let error = new_object(&mut list, &mut ctx, bad, None, 0).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}

#[test]
fn starting_veterancy_gives_the_veterancy_upgrades() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = |name: &[u8]| data.things.find_index(name).unwrap();
    let (recruit, untrained) = (template(b"Recruit"), template(b"Untrained"));
    let player = players.players[1].default_team.unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 2,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let mask = |level: &str, ctx: &mut NewObjectContext<'_>| {
        let name = format!("Upgrade_Veterancy_{level}");
        1u128
            << ctx
                .upgrades
                .find(name.as_bytes(), ctx.name_keys)
                .unwrap()
                .mask_bit
    };
    let (veteran, elite) = (mask("VETERAN", &mut ctx), mask("ELITE", &mut ctx));

    // Produced veteran, then raised to elite by the module without a
    // science; the heroic one needs a science the player lacks, and the
    // regular one never lowers the level. Each level keeps its upgrade.
    let index = new_object(&mut list, &mut ctx, recruit, Some(player), 0).unwrap();
    let object = &list.objects[index];
    assert_eq!((object.veterancy_level, object.experience), (2, 100));
    assert_eq!(object.upgrades_completed, veteran | elite);
    assert_eq!(
        (object.weapon_set_flags, object.weapon_bonus_condition),
        (1 << 1, 1 << 10)
    );
    assert!(object
        .modules
        .iter()
        .any(|m| m.upgrade.as_ref().is_some_and(|u| u.executed)));

    // An untrainable object keeps its level.
    let index = new_object(&mut list, &mut ctx, untrained, Some(player), 0).unwrap();
    let object = &list.objects[index];
    assert_eq!((object.veterancy_level, object.upgrades_completed), (0, 0));
}

#[test]
fn map_properties_reach_the_body_and_the_script_status() {
    use iron_dunes_core::dict::Dict;
    use iron_dunes_logic::body::{health, ActiveBody, BODY_RUBBLE};
    use iron_dunes_logic::properties::update_obj_values_from_map_properties;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = |name: &[u8]| data.things.find_index(name).unwrap();
    let (bunker, ruin, rock) = (template(b"Bunker"), template(b"Ruin"), template(b"Rock"));
    let player = players.players[1].default_team.unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 2,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    ctx.body.health_bonus = [1.0, 1.2, 1.3, 1.5];

    // An inactive body has no health and is dead from the start; a
    // structure made with none is rubble.
    let index = new_object(&mut list, &mut ctx, rock, None, 0).unwrap();
    assert!(list.objects[index].effectively_dead);
    assert_eq!(health(&list.objects[index]), 0.0);
    let index = new_object(&mut list, &mut ctx, ruin, None, 0).unwrap();
    let object = &list.objects[index];
    let body = object.modules[object.body.unwrap()].state.clone();
    assert!(matches!(
        body,
        ModuleState::ActiveBody(ActiveBody {
            damage_state: BODY_RUBBLE,
            ..
        })
    ));
    assert_eq!((object.geometry.height, object.status), (1.0, 1 << 5));
    assert!(!object.effectively_dead);

    // The radar is granted as the bunker is made.
    let index = new_object(&mut list, &mut ctx, bunker, Some(player), 0).unwrap();
    assert_eq!(ctx.players.players[1].radar_count, 1);
    let mut properties = Dict::default();
    let mut set = |ctx: &mut NewObjectContext<'_>, key: &str, value| {
        properties.set(ctx.name_keys.name_to_key(key.as_bytes()), value)
    };
    set(
        &mut ctx,
        "objectName",
        DictValue::AsciiString(b"Bunker1".to_vec()),
    );
    set(&mut ctx, "objectMaxHPs", DictValue::Int(300));
    set(&mut ctx, "objectInitialHealth", DictValue::Int(50));
    set(&mut ctx, "objectVeterancy", DictValue::Int(1));
    set(&mut ctx, "objectAggressiveness", DictValue::Int(2));
    set(&mut ctx, "objectRecruitableAI", DictValue::Bool(false));
    set(&mut ctx, "objectSelectable", DictValue::Bool(false));
    set(&mut ctx, "objectEnabled", DictValue::Bool(false));
    set(&mut ctx, "objectPowered", DictValue::Bool(true));
    set(&mut ctx, "objectIndestructible", DictValue::Bool(true));
    set(&mut ctx, "objectTargetable", DictValue::Bool(true));
    set(&mut ctx, "objectVisualRange", DictValue::Int(-5));
    set(
        &mut ctx,
        "objectGrantUpgrade0",
        DictValue::AsciiString(b"Nope".to_vec()),
    );
    set(
        &mut ctx,
        "objectGrantUpgrade1",
        DictValue::AsciiString(b"Upgrade_Other".to_vec()),
    );
    set(
        &mut ctx,
        "objectGrantUpgrade3",
        DictValue::AsciiString(b"Upgrade_Cost".to_vec()),
    );
    update_obj_values_from_map_properties(&mut list, index, &properties, &mut ctx).unwrap();

    let object = &list.objects[index];
    assert_eq!(object.name, b"Bunker1");
    // 300 most, then half of it, then a veteran's 1.2 times, half kept.
    let ModuleState::ActiveBody(body) = &object.modules[object.body.unwrap()].state else {
        panic!("no active body");
    };
    assert_eq!(
        (body.max_health, body.initial_health, body.current_health),
        (360.0, 360.0, 180.0)
    );
    assert_eq!((body.indestructible, body.armor_set_flags), (true, 1));
    assert_eq!(object.veterancy_level, 1);
    let ai = object.modules.iter().find_map(|m| match &m.state {
        ModuleState::Ai(ai) => Some(ai),
        _ => None,
    });
    let ai = ai.unwrap();
    assert_eq!((ai.attitude, ai.is_recruitable), (2, false));
    assert!(!object.is_selectable);
    // Script disabled (not unpowered) and targetable; disabling takes the
    // radar back.
    assert_eq!(object.script_status, 0x01 | 0x10);
    assert_eq!(object.disabled_mask, 1 << 11);
    assert_eq!(ctx.players.players[1].radar_count, 0);
    assert_eq!(object.vision_range, 0.0);
    // An unknown upgrade is skipped; the missing third key ends the list.
    let upgrade = |name: &[u8], ctx: &mut NewObjectContext<'_>| {
        1u128 << ctx.upgrades.find(name, ctx.name_keys).unwrap().mask_bit
    };
    let other = upgrade(b"Upgrade_Other", &mut ctx);
    let cost = upgrade(b"Upgrade_Cost", &mut ctx);
    let object = &list.objects[index];
    assert_ne!(object.upgrades_completed & other, 0);
    assert_eq!(object.upgrades_completed & cost, 0);
}

#[test]
fn set_upgrades_change_the_locomotors_and_weapon_flags() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let hero = data.things.find_index(b"Hero").unwrap();
    let player = players.players[1].default_team.unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 2,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    // Made elite, the hero's AI chooses its upgraded normal set, drawing
    // for its two locomotors, and gets the upgraded weapon set flag.
    let index = new_object(&mut list, &mut ctx, hero, Some(player), 0).unwrap();
    let object = &list.objects[index];
    let ai = object.modules.iter().find_map(|m| match &m.state {
        ModuleState::Ai(ai) => Some(ai),
        _ => None,
    });
    let ai = ai.unwrap();
    assert!(ai.upgraded_locomotors);
    assert_eq!(ai.current_locomotor_set, Some(1));
    assert_eq!(ai.locomotor_set.locomotors.len(), 2);
    assert_eq!(object.weapon_set_flags, 1 << 1 | 1 << 3);
}

#[test]
fn an_overlords_turret_rides_its_fire_point() {
    use iron_dunes_logic::object::{set_orientation, set_position};
    use std::f32::consts::FRAC_PI_2;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let avenger = data.things.find_index(b"Avenger").unwrap();
    let player = players.players[1].default_team.unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    // The fire point is 7 behind and 8 up, turned a quarter.
    let h = 0.5f32.sqrt();
    let art = art_of(
        "tank",
        w3d_model(
            "TANK",
            &[("FIREPOINT01", [-7.0, 0.0, 8.0], [0.0, 0.0, h, h])],
        ),
    );
    art.borrow_mut().standard_public_bones = vec![b"FirePoint".to_vec()];
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: Some(&art),
    };
    let tank = new_object(&mut list, &mut ctx, avenger, Some(player), 0).unwrap();
    let turret = list
        .objects
        .iter()
        .position(|o| o.contained_by == Some(tank))
        .unwrap();
    // The payload registers from the tank's `onObjectCreated`, before the
    // tank itself; retail prepends each registration, so its list has the
    // tank first even though the turret was registered first.
    let listed: Vec<_> = list.iter_list().map(|o| o.id).collect();
    assert_eq!(listed, [list.objects[tank].id, list.objects[turret].id]);
    let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4);
    // Made at the origin: the fire point's own transform, as the tank's
    // first rider is not enclosed.
    let o = &list.objects[turret];
    assert!(close(o.position, [-7.0, 0.0, 8.0]), "{:?}", o.position);
    assert!((o.orientation - FRAC_PI_2).abs() < 1e-5);
    assert!(o.rotation.is_some());
    // Turned and moved, the tank takes its turret along.
    set_orientation(&mut list, &ctx, tank, FRAC_PI_2).unwrap();
    set_position(&mut list, &ctx, tank, [100.0, 50.0, 0.0]).unwrap();
    let o = &list.objects[turret];
    assert!(close(o.position, [100.0, 43.0, 8.0]), "{:?}", o.position);
    assert!((o.orientation - std::f32::consts::PI).abs() < 1e-5);
    // A turret without a contain goes with the tank.
    iron_dunes_logic::destroy::destroy_object(&mut list, &mut ctx, tank).unwrap();
    let destroyed = iron_dunes_logic::object::OBJECT_STATUS_DESTROYED;
    assert_ne!(list.objects[turret].status & destroyed, 0);
}

#[test]
fn a_transport_makes_its_payload_inside_at_its_first_update() {
    use iron_dunes_logic::contain::TransportContain;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::object::set_position;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let crawler = data.things.find_index(b"Crawler").unwrap();
    let rifleman = data.things.find_index(b"Rifleman").unwrap();
    let player = players.players[1].default_team.unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 1000,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let transport = new_object(&mut list, &mut ctx, crawler, Some(player), 0).unwrap();
    set_position(&mut list, &ctx, transport, [100.0, 50.0, 0.0]).unwrap();
    // Its first update is on frame 1.
    for _ in 0..2 {
        assert_eq!(list.objects.len(), 1);
        update_objects(&mut list, &mut ctx).unwrap();
    }
    // Three are made; with two slots each, only the first fits.
    let made: Vec<_> = list.objects.iter().map(|o| o.template).collect();
    assert_eq!(made, [crawler, rifleman, rifleman, rifleman]);
    let module = list.objects[transport]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Transport(_)))
        .unwrap();
    let ModuleState::Transport(contain) = &list.objects[transport].modules[module].state else {
        unreachable!()
    };
    assert_eq!(
        **contain,
        TransportContain {
            contained: vec![1],
            stealth_units_contained: 0,
            // The update forgets who entered.
            player_entered_mask: 0,
            load_sounds_enabled: true,
            extra_slots_in_use: 1,
            redirection_activated: false,
            portable_structure_id: None,
            payload_created: true,
            // LOADED and WEAPONSET_PLAYER_UPGRADE, at the update's check.
            condition_state: 1 << 70 | 1 << 17,
            frame_exit_not_busy: 0,
            containing: false,
            door_close_countdown: 0,
            which_exit_path: 1,
            passengers_allowed_to_fire_set: false,
        }
    );
    // Its rifle (not its knife) arms the transport.
    assert_eq!(list.objects[transport].weapon_set_flags, 1 << 3);
    // Enclosed: out of the partition, masked and unselectable, held, and
    // at the transport (it has no art).
    let rider = &list.objects[1];
    assert_eq!(rider.contained_by, Some(transport));
    assert_eq!(rider.position, [100.0, 50.0, 0.0]);
    assert_eq!(rider.status & (1 << 22 | 1 << 4), 1 << 22 | 1 << 4);
    assert_eq!(rider.disabled_mask, 1 << 3);
    assert!(list.partition.data[1].is_none());
    assert!(!list.partition.modules.contains(&1));
    for other in [2, 3] {
        assert_eq!(list.objects[other].contained_by, None);
        assert!(list.partition.data[other].is_some());
    }
}

#[test]
fn a_bike_takes_its_riders_weapons_status_and_locomotors() {
    use iron_dunes_logic::frame::update_objects;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let bike = data.things.find_index(b"RiderBike").unwrap();
    let player = players.players[1].default_team.unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 1000,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
    let made = new_object(&mut list, &mut ctx, bike, Some(player), 0).unwrap();
    for _ in 0..2 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    // A bike ignores its slots: both riders get on.
    let module = list.objects[made]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Transport(_)))
        .unwrap();
    let ModuleState::Transport(contain) = &list.objects[made].modules[module].state else {
        unreachable!()
    };
    assert_eq!(contain.contained, [1, 2]);
    assert_eq!(contain.extra_slots_in_use, 2);
    // LOADED and RIDER1.
    assert_eq!(contain.condition_state, 1 << 70 | 1 << 100);
    let o = &list.objects[made];
    assert_eq!(o.weapon_set_flags, 1 << 9);
    assert_eq!(o.status & 1 << 30, 1 << 30);
    let taxiing = iron_dunes_data::module::LOCOMOTOR_SET_NAMES
        .iter()
        .position(|&n| n == "SET_TAXIING");
    let ai = last_ai(o);
    assert_eq!(ai.current_locomotor_set, taxiing);
    assert_eq!(ai.current_locomotor, Some(0));
    for rider in [1, 2] {
        assert_eq!(list.objects[rider].contained_by, Some(made));
    }
    // When the bike dies, its riders are destroyed with it.
    let info = iron_dunes_logic::body::DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    };
    iron_dunes_logic::body::attempt_damage(&mut list, &mut ctx, made, &info).unwrap();
    assert!(list.objects[made].effectively_dead);
    let ModuleState::Transport(contain) = &list.objects[made].modules[module].state else {
        unreachable!()
    };
    assert!(contain.contained.is_empty());
    for rider in [1, 2] {
        assert_eq!(list.objects[rider].contained_by, None);
        assert_ne!(
            list.objects[rider].status & iron_dunes_logic::object::OBJECT_STATUS_DESTROYED,
            0
        );
    }
}

#[test]
fn capturing_an_overlord_takes_its_rider_along() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let carrier = data.things.find_index(b"Carrier").unwrap();
    let player = players.players[1].default_team.unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 2,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let index = new_object(&mut list, &mut ctx, carrier, Some(player), 0).unwrap();
    let rider = 1;
    assert_eq!(list.objects[rider].contained_by, Some(index));
    let other = ctx.players.players[0].default_team.unwrap();
    iron_dunes_logic::capture::set_team(&mut list, &mut ctx, index, other).unwrap();
    assert_eq!(list.objects[index].team, other);
    assert_eq!(list.objects[rider].team, other);
}

#[test]
fn an_overlord_makes_its_payload_inside_its_constructor() {
    use iron_dunes_logic::contain::TransportContain;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let carrier = data.things.find_index(b"Carrier").unwrap();
    let player = players.players[1].default_team.unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 2,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let index = new_object(&mut list, &mut ctx, carrier, Some(player), 0).unwrap();
    assert_eq!(index, 0);
    // The payload is made in order (a missing template is skipped), each
    // registered before the carrier; only the first turret fits.
    let made: Vec<_> = list.objects.iter().map(|o| (o.id, o.template)).collect();
    let template = |name: &[u8]| data.things.find_index(name).unwrap();
    assert_eq!(
        made,
        [
            (1, carrier),
            (2, template(b"Turret")),
            (3, template(b"Unarmed")),
            (4, template(b"Turret"))
        ]
    );
    assert_eq!(list.registered, [1, 2, 3, 0]);
    let ModuleState::Overlord(contain) =
        &list.objects[0].modules[list.objects[0].modules.len() - 2].state
    else {
        panic!("no overlord");
    };
    assert_eq!(
        **contain,
        TransportContain {
            contained: vec![1],
            stealth_units_contained: 0,
            player_entered_mask: 1 << 1,
            load_sounds_enabled: true,
            extra_slots_in_use: 0,
            redirection_activated: true,
            portable_structure_id: None,
            payload_created: true,
            condition_state: 0,
            frame_exit_not_busy: 0,
            containing: false,
            door_close_countdown: 0,
            which_exit_path: 1,
            passengers_allowed_to_fire_set: false,
        }
    );
    let turret = &list.objects[1];
    assert_eq!(
        (turret.contained_by, turret.contained_by_frame),
        (Some(0), 2)
    );
    assert_eq!((turret.disabled_mask, turret.experience_sink), (1 << 3, 1));
    assert_eq!(turret.status & (1 << 4), 1 << 4);
    for other in [2, 3] {
        assert_eq!(list.objects[other].contained_by, None);
    }

    // Each AI machine's construction draws the three attack-move
    // sub-machines' idle offsets and its own; the payload's AI modules draw
    // before the carrier's own.
    let machine_offsets = |o: usize| {
        list.objects[o].modules.iter().find_map(|m| match &m.state {
            ModuleState::Ai(ai) => ai.machine.as_ref().map(|m| {
                (
                    m.attack_move_idle_sleep_offset,
                    m.attack_follow_team_idle_sleep_offset,
                    m.attack_follow_individuals_idle_sleep_offset,
                    m.idle_initial_sleep_offset,
                )
            }),
            _ => None,
        })
    };
    let offsets: Vec<_> = [1, 3, 0].iter().map(|&o| machine_offsets(o)).collect();
    let mut expected = Random::new(1);
    let draws: Vec<_> = (0..3)
        .map(|_| {
            let attack_move = expected.inclusive_i32(0, 60) as u16;
            let follow_team = expected.inclusive_i32(0, 60) as u16;
            let follow_individuals = expected.inclusive_i32(0, 60) as u16;
            let idle = expected.inclusive_i32(0, 60) as u16;
            (attack_move, follow_team, follow_individuals, idle)
        })
        .collect();
    assert_eq!(offsets, draws.into_iter().map(Some).collect::<Vec<_>>());
}

#[test]
fn a_minefield_rings_its_object_once_upgraded() {
    use iron_dunes_logic::minefield::GenerateMinefield;
    use iron_dunes_logic::properties::update_obj_values_from_map_properties;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let layer = data.things.find_index(b"Minelayer").unwrap();
    let mine = data.things.find_index(b"FieldMine").unwrap();
    let player = players.players[1].default_team.unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(3);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 2,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let index = new_object(&mut list, &mut ctx, layer, Some(player), 0).unwrap();
    list.objects[index].position = [100.0, 200.0, 0.0];
    let mut expected = ctx.random.clone();
    let mut properties = Dict::default();
    let key = ctx.name_keys.name_to_key(b"objectGrantUpgrade0");
    properties.set(key, DictValue::AsciiString(b"Upgrade_Mines".to_vec()));
    update_obj_values_from_map_properties(&mut list, index, &properties, &mut ctx).unwrap();

    // The box's bounding circle (50) and a mine's radius: one ring of
    // ceil(2 pi 80 / 60) mines, as the next would be past 40.
    let radius = 80.0f32;
    let pi = std::f32::consts::PI;
    let inc = 2.0 * pi / 9.0;
    // FieldMine's bounding radius (30) times the retail-parsed 10% jitter.
    let mine_jitter = 30.0 * (10.0 * 0.01);
    let mines: Vec<_> = list.objects.iter().skip(1).collect();
    assert_eq!(mines.len(), 9);
    let mut angle = 0.0f32;
    for made in &mines {
        // `placeMinesAroundCircle` multiplies by the extended `Cos`/`Sin`
        // on the x87 stack (0x66f2ce-0x66f2e4).
        let (sin, cos) = iron_dunes_core::fast_math::x87_sin_cos_ext(angle);
        let x = 100.0
            + iron_dunes_core::fast_math::x87_mul_ext(radius, cos)
            + expected.real_f32(-mine_jitter, mine_jitter);
        let y = 200.0
            + iron_dunes_core::fast_math::x87_mul_ext(radius, sin)
            + expected.real_f32(-mine_jitter, mine_jitter);
        let orient = expected.real_f32(-pi, pi);
        assert_eq!(made.template, mine);
        assert_eq!(made.team, player);
        assert_eq!((made.position, made.orientation), ([x, y, 0.0], orient));
        assert_eq!(made.producer, list.objects[index].id);
        let ModuleState::Minefield(field) = &made.modules[made.modules.len() - 1].state else {
            panic!("a MinefieldBehavior");
        };
        assert_eq!(
            (field.virtual_mines_remaining, field.scoot_frames_left),
            (8, 0)
        );
        angle += inc;
    }
    assert_eq!(*ctx.random, expected);
    let state = list.objects[index]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::GenerateMinefield(g) => Some(g),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        **state,
        GenerateMinefield {
            generated: true,
            mine_list: (2..=10).collect(),
            ..GenerateMinefield::default()
        }
    );
}

#[test]
fn due_update_modules_run_in_heap_order_and_sleep() {
    use iron_dunes_logic::frame::update_objects;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = |name: &[u8]| data.things.find_index(name).unwrap();
    let (hut, trap, field) = (
        template(b"TechHut"),
        template(b"Trap"),
        template(b"Minefield"),
    );
    let (neutral, player) = (
        players.players[0].default_team,
        players.players[1].default_team,
    );
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let neutral_hut = new_object(&mut list, &mut ctx, hut, neutral, 0).unwrap();
    let captured_hut = new_object(&mut list, &mut ctx, hut, player, 0).unwrap();
    let held_trap = new_object(&mut list, &mut ctx, trap, player, 0).unwrap();
    let watching = new_object(&mut list, &mut ctx, field, player, 0).unwrap();
    // Held, the trap does not update, so its detonation is not reached.
    list.objects[held_trap].disabled_mask = 1 << 3;
    list.objects[held_trap].disabled_till_frame[3] = UPDATE_SLEEP_FOREVER;

    // Nothing is due on frame 0: registration wakes modules on frame 1.
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(ctx.frame, 1);
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(ctx.frame, 2);
    let last = |object: usize| {
        schedule(
            &list.objects[object],
            list.objects[object].modules.len() - 1,
        )
    };
    // A neutral tech building sleeps forever; a playable side's pulses
    // every 500 ms.
    assert_eq!(last(neutral_hut), Some((UPDATE_SLEEP_FOREVER, 2)));
    assert_eq!(last(captured_hut), Some((1 + 15, 2)));
    // The held trap and the upgradable minefield wake next frame.
    assert_eq!(last(held_trap), Some((2, 2)));
    assert_eq!(last(watching), Some((2, 2)));

    // Once the trap is no longer disabled, its update is reached: with
    // every slot primary, it is in its detonation slot. This fixture has no
    // body, so the kill is a no-op, but the trap records the detonation.
    list.objects[held_trap].disabled_mask = 0;
    update_objects(&mut list, &mut ctx).expect("the trap detonates");
    let trap = list.objects[held_trap]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::DemoTrap(trap) => Some(trap),
            _ => None,
        })
        .expect("a demo trap");
    assert!(trap.detonated);
}

#[test]
fn a_discrete_circle_keeps_the_last_edge_of_each_row() {
    use iron_dunes_logic::partition::DiscreteCircle;
    let circle = DiscreteCircle::new(0, 0, 2);
    assert_eq!(circle.edges, [(-1, 1, 2), (-2, 2, 1), (-2, 2, 0)]);
    let mut rows = Vec::new();
    circle.draw(|x1, x2, y| rows.push((x1, x2, y)));
    assert_eq!(
        rows,
        [(-1, 1, 2), (-1, 1, -2), (-2, 2, 1), (-2, 2, -1), (-2, 2, 0)]
    );
}

#[test]
fn the_partition_covers_cells_and_its_objects_look_from_them() {
    use iron_dunes_logic::partition::{self, CellShroudStatus};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let tank = data.things.find_index(b"Tank").unwrap();
    data.things.templates[tank].threat_value = 100;
    data.global_data.partition_cell_size = 40.0;
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    // 200 units at 40 a cell is 5 cells, which the original's ceiling
    // makes 6.
    list.partition.init(&data.global_data, Some(&terrain));
    assert_eq!(list.partition.cell_count, [6, 6]);
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let made = new_object(&mut list, &mut ctx, tank, player, 0).unwrap();
    list.objects[made].position = [100.0, 100.0, 0.0];
    assert_eq!(list.partition.dirty, [made]);
    partition::update(&mut list, &mut ctx).unwrap();
    assert!(list.partition.dirty.is_empty());

    // The small sphere covers only the cell it is in, of the 4 it may.
    let cell = list.partition.cell_at(2, 2).unwrap();
    let data = list.partition.data[made].as_ref().unwrap();
    assert_eq!(
        (data.cells.as_slice(), data.coi_array_count),
        ([cell].as_slice(), 4)
    );
    assert_eq!(list.partition.cells[cell].cois, [made]);

    // It looks 150 units, 4 cells, for its own player, and threatens
    // its player's cells falling off to nothing at 5 cells.
    let cells = &list.partition.cells;
    let at = |x, y| &cells[list.partition.cell_at(x, y).unwrap()];
    assert_eq!(at(2, 2).shroud_status(1), CellShroudStatus::Clear);
    assert_eq!(at(5, 5).shroud_status(1), CellShroudStatus::Clear);
    assert_eq!(at(2, 2).shroud_status(0), CellShroudStatus::Shrouded);
    assert_eq!((at(2, 2).threat[1], at(3, 2).threat[1]), (100, 80));
    assert_eq!(at(2, 2).threat[0], 0);
    let look = list.objects[made].sightings.look;
    assert_eq!((look.how_far, look.for_whom), (150.0, 0b10));

    // A second tank 10 away shares the cell but does not touch it.
    let other = new_object(&mut list, &mut ctx, tank, player, 0).unwrap();
    list.objects[other].position = [110.0, 100.0, 0.0];
    partition::update(&mut list, &mut ctx).unwrap();
    assert!(list.partition.dirty.is_empty());
    // One touching it collides, and with no AI, physics would push it
    // away, which is not ported.
    let third = new_object(&mut list, &mut ctx, tank, player, 0).unwrap();
    list.objects[third].position = [101.0, 100.0, 0.0];
    partition::update(&mut list, &mut ctx).unwrap();
    // With no AI, physics pushes the two apart by their overlap (1, as
    // far apart as their unit spheres' radius) over the distance (1, the
    // least it takes), over their unit mass, each recording the other;
    // the untouched one is not pushed.
    let pushed = |i: usize| {
        let o = &list.objects[i];
        let m = o
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Physics(_)))
            .unwrap();
        let ModuleState::Physics(p) = &o.modules[m].state else {
            unreachable!()
        };
        (p.accel, p.last_collidee, schedule(o, m).unwrap().0)
    };
    let id = |i: usize| list.objects[i].id;
    assert_eq!(pushed(made), ([-1.0, 0.0, 0.0], id(third), 1));
    assert_eq!(pushed(third), ([1.0, 0.0, 0.0], id(made), 1));
    assert_eq!(pushed(other).0, [0.0; 3]);
}

#[test]
fn collide_tests_follow_the_original_geometry() {
    use iron_dunes_data::thing::GeometryInfo;
    use iron_dunes_logic::collide::{collide_test, CollideInfo, CollideLocAndNormal};
    let info = |position: [f32; 3], geometry_type, major, minor, angle| CollideInfo {
        position,
        geom: GeometryInfo {
            geometry_type,
            is_small: false,
            height: 10.0,
            major_radius: major,
            minor_radius: minor,
        },
        angle,
    };
    let mut cinfo = CollideLocAndNormal::default();
    // Spheres touch at the sum of their radii; the location is on the
    // first's surface toward the second.
    let a = info([0.0, 0.0, 0.0], 0, 2.0, 2.0, 0.0);
    let b = info([3.0, 0.0, 0.0], 0, 1.0, 1.0, 0.0);
    assert!(collide_test(&a, &b, &mut cinfo));
    assert_eq!(
        (cinfo.loc, cinfo.normal),
        ([2.0, 0.0, 0.0], [1.0, 0.0, 0.0])
    );
    let far = info([3.1, 0.0, 0.0], 0, 1.0, 1.0, 0.0);
    assert!(!collide_test(&a, &far, &mut CollideLocAndNormal::default()));
    // Boxes collide when a corner of one is in the other: a box turned
    // a quarter turn reaches 4 along x, not 8.
    let long = info([0.0, 0.0, 0.0], 2, 8.0, 1.0, 0.0);
    let turned = info([12.0, 0.0, 0.0], 2, 8.0, 1.0, std::f32::consts::FRAC_PI_2);
    assert!(!collide_test(
        &long,
        &turned,
        &mut CollideLocAndNormal::default()
    ));
    let near = info([8.5, 0.0, 0.0], 2, 8.0, 1.0, std::f32::consts::FRAC_PI_2);
    assert!(collide_test(&long, &near, &mut cinfo));
    // Cylinders closer than the smallest radius collide outright, the
    // location halfway up the lower's top.
    let c = info([0.0, 0.0, 0.0], 1, 5.0, 5.0, 0.0);
    let d = info([1.0, 0.0, 4.0], 1, 5.0, 5.0, 0.0);
    assert!(collide_test(&c, &d, &mut cinfo));
    assert_eq!(cinfo.loc[2], (4.0 + 0.0 + 10.0) * 0.5);
}

#[test]
fn the_pathfinder_marks_structures_and_picks_the_current_locomotor() {
    use iron_dunes_logic::module::ModuleState;
    use iron_dunes_logic::pathfind::{self, CellType};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    let soldier = data.things.find_index(b"Soldier").unwrap();
    let structure = data.things.find_index(b"Minelayer").unwrap();
    let current = |list: &ObjectList, object: usize| {
        list.objects[object]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Ai(ai) => Some((ai.current_locomotor, ai.current_locomotor_known)),
                _ => None,
            })
            .unwrap()
    };
    // Before the map is classified, the current locomotor is unknown.
    let early = new_object(&mut list, &mut ctx, soldier, player, 0).unwrap();
    assert_eq!(current(&list, early), (None, false));

    // A structure made before newMap is marked by it: a 60 by 80 box
    // steps in half cells, 13 by 17 steps by the original's ceiling.
    let first = new_object(&mut list, &mut ctx, structure, player, 0).unwrap();
    list.objects[first].position = [100.0, 100.0, 0.0];
    pathfind::new_map(&mut list, &ctx);
    let pathfinder = &list.pathfinder;
    assert_eq!(pathfinder.extent_hi, [19, 19]);
    let kind = |x, y| pathfinder.cell(x, y).unwrap().kind;
    let obstacles: Vec<_> = (0..20)
        .flat_map(|x| (0..20).map(move |y| (x, y)))
        .filter(|&(x, y)| kind(x, y) == CellType::Obstacle)
        .collect();
    let expected: Vec<_> = (7..14).flat_map(|x| (6..15).map(move |y| (x, y))).collect();
    assert_eq!(obstacles, expected);
    assert_eq!(pathfinder.infos_in_use, 63);
    let info = pathfinder.cell(7, 6).unwrap().info.unwrap();
    assert_eq!(info.obstacle, list.objects[first].id);
    // Clear cells beside it, but not only diagonally, are pinched.
    let pinched = |x, y| pathfinder.cell(x, y).unwrap().pinched;
    assert!(pinched(6, 10) && pinched(6, 6) && !pinched(6, 5));
    assert_eq!(kind(6, 10), CellType::Clear);

    // The zones came before the footprint: a zone for each block of ten
    // by ten clear cells, all one hierarchically, and the 16 layers'.
    // The structure's cells lost theirs, and the zones are due again at
    // frame 2.
    let zones = &pathfinder.zones;
    let zone = |x, y| pathfinder.cell(x, y).unwrap().zone;
    assert_eq!(zones.unknown, None);
    assert_eq!(zones.max_zone, 1 + 4 + 16);
    assert_eq!(
        [zone(0, 0), zone(0, 19), zone(19, 0), zone(19, 19)],
        [1, 2, 3, 4]
    );
    assert_eq!(zones.hierarchical[1..5], [1; 4]);
    assert_eq!((zone(7, 6), zone(13, 14)), (0, 0));
    assert_eq!(zones.next_frame_to_calculate, 2);
    // Before then the pathfinder's update takes the logical extent (the
    // 20 by 20 boundary's cells, less the last) and finds no paths, none
    // being queued.
    let mut later = list.clone();
    pathfind::process_pathfind_queue(&mut later, &mut ctx, 1).unwrap();
    assert_eq!(later.pathfinder.logical_extent, [[0, 0], [19, 19]]);
    later.pathfinder.logical_extent = [[0, 0]; 2];
    assert_eq!(later.pathfinder, list.pathfinder);
    pathfind::process_pathfind_queue(&mut later, &mut ctx, 2).unwrap();
    let pathfinder = &later.pathfinder;
    let (zones, zone) = (&pathfinder.zones, |x, y| {
        pathfinder.cell(x, y).unwrap().zone
    });
    assert_eq!(zones.next_frame_to_calculate, u32::MAX);
    // The structure's cells, in four blocks, are one zone apart from the
    // ground's, but one with it as terrain; a ground locomotor sees them
    // apart.
    let (obstacle, ground) = (zone(7, 6), zone(0, 0));
    let h = |z: u16| zones.hierarchical[z as usize];
    assert!(obstacle != 0 && h(obstacle) == h(zone(13, 14)) && h(obstacle) != h(ground));
    assert_eq!(
        zones.terrain[obstacle as usize],
        zones.terrain[ground as usize]
    );
    assert_ne!(
        zones.effective_zone(1, false, obstacle),
        zones.effective_zone(1, false, ground)
    );
    // Flying, all is zone 1.
    assert_eq!(zones.effective_zone(1 << 3, false, obstacle), 1);

    // On a clear cell the soldier walks; made inside an obstacle at the
    // origin it hovers, its first locomotor that flies.
    let walker = new_object(&mut list, &mut ctx, soldier, player, 0).unwrap();
    assert_eq!(current(&list, walker), (Some(0), true));
    let second = new_object(&mut list, &mut ctx, structure, player, 0).unwrap();
    pathfind::add_object_to_pathfind_map(&mut list, &ctx, second);
    assert_eq!(list.pathfinder.cell(0, 0).unwrap().kind, CellType::Obstacle);
    let hoverer = new_object(&mut list, &mut ctx, soldier, player, 0).unwrap();
    assert_eq!(current(&list, hoverer), (Some(1), true));
}

#[test]
fn an_idle_unit_claims_its_goal_and_moves_onto_it_on_frame_1() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::ModuleState;
    use iron_dunes_logic::pathfind::{self, CellFlags};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let walker = data.things.find_index(b"Walker").unwrap();
    let made = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    list.objects[made].position = [101.3, 57.8, 0.0];
    // A 10 wide unit sits in the middle of one cell, which it claims.
    assert_eq!(
        pathfind::radius_and_center(&list.objects[made].geometry),
        (0, true)
    );
    let ai = |list: &ObjectList| {
        list.objects[made]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Ai(ai) => Some(ai.as_ref().clone()),
                _ => None,
            })
            .unwrap()
    };
    let offset = u32::from(ai(&list).machine.unwrap().idle_initial_sleep_offset);

    // Frame 0 updates nothing; on frame 1 the idle state puts the unit in
    // the middle of its cell.
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(list.objects[made].position, [101.3, 57.8, 0.0]);
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(list.objects[made].position, [105.0, 55.0, 0.0]);
    // Moving there, to a new integer position, it stands on the cell too
    // (Object::setTriggerAreaFlagsForChangeInPosition's updatePos).
    let state = ai(&list);
    assert_eq!(state.pathfind_goal_cell, [10, 5]);
    assert_eq!(state.pathfind_cur_cell, [10, 5]);
    assert_eq!(list.objects[made].i_pos, [105, 55]);
    let cell = list.pathfinder.cell(10, 5).unwrap();
    assert_eq!(cell.goal_unit(), list.objects[made].id);
    assert_eq!(cell.info.unwrap().pos_unit, list.objects[made].id);
    assert_eq!(cell.flags, CellFlags::UnitPresentFixed);
    assert_eq!(list.pathfinder.infos_in_use, 1);
    // Its idle state sleeps two seconds and its offset; without physics
    // its locomotor wants calling every frame.
    assert_eq!(state.machine.unwrap().sleep_till, 1 + 60 + offset);
    assert_eq!(state.current_locomotor, Some(0));
    let module = list.objects[made]
        .modules
        .iter()
        .find(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    assert_eq!(module.update.unwrap().next_call_frame(), 2);

    // Moved within the integer position, nothing changes; moved a cell
    // over, it leaves its cell, still its goal, for the next.
    let id = list.objects[made].id;
    iron_dunes_logic::object::set_position(&mut list, &ctx, made, [105.4, 55.0, 0.0]).unwrap();
    assert_eq!(ai(&list).pathfind_cur_cell, [10, 5]);
    iron_dunes_logic::object::set_position(&mut list, &ctx, made, [115.0, 55.0, 0.0]).unwrap();
    assert_eq!(ai(&list).pathfind_cur_cell, [11, 5]);
    let old = list.pathfinder.cell(10, 5).unwrap();
    assert_eq!(old.flags, CellFlags::UnitGoal);
    assert_eq!(
        old.info.unwrap().pos_unit,
        iron_dunes_logic::object::INVALID_ID
    );
    let new = list.pathfinder.cell(11, 5).unwrap();
    assert_eq!(new.flags, CellFlags::UnitPresentMoving);
    assert_eq!(new.info.unwrap().pos_unit, id);
    assert_eq!(list.pathfinder.infos_in_use, 2);
    // Leaving the pathfinder's map, as a rider does, frees both.
    pathfind::remove_unit_from_pathfind_map(&mut list, &ctx, made).unwrap();
    assert_eq!(ai(&list).pathfind_cur_cell, [-1, -1]);
    assert_eq!(ai(&list).pathfind_goal_cell, [-1, -1]);
    assert_eq!(list.pathfinder.infos_in_use, 0);
}

#[test]
fn an_overlapping_unit_looks_for_the_nearest_cell_it_can_claim() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::pathfind::{self, destination};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let walker = data.things.find_index(b"Walker").unwrap();
    // The first walker claims cell (10, 5) as its idle state starts.
    let first = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    list.objects[first].position = [101.3, 57.8, 0.0];
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(list.objects[first].position, [105.0, 55.0, 0.0]);

    // A second on top of it may not take its ally's goal: the spiral's
    // first step, a cell to the right, is free.
    let second = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    list.objects[second].position = [105.0, 55.0, 0.0];
    let mut dest = list.objects[second].position;
    assert!(destination::adjust_to_possible_destination(&list, &ctx, second, &mut dest).unwrap());
    assert_eq!(dest, [115.0, 55.0, 0.0]);
    // Its own goal it may keep, and the destination stands.
    let mut dest = list.objects[first].position;
    assert!(destination::adjust_to_possible_destination(&list, &ctx, first, &mut dest).unwrap());
    assert_eq!(dest, [105.0, 55.0, 0.0]);
    // Off the map, it fails at once.
    let mut dest = [-30.0, 55.0, 0.0];
    assert!(!destination::adjust_to_possible_destination(&list, &ctx, second, &mut dest).unwrap());
    assert_eq!(dest, [-30.0, 55.0, 0.0]);
    // Cells off the map cannot be claimed.
    assert!(!destination::check_destination(&list, &ctx, second, [-1, 5], 0, 0, true).unwrap());
    assert!(destination::check_destination(&list, &ctx, second, [0, 5], 0, 0, true).unwrap());
}

#[test]
fn a_computer_players_alert_move_turns_into_an_attack_move() {
    use iron_dunes_logic::ai::moving::ai_move_to_position;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::player::PlayerType;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1].player_type = PlayerType::Computer;
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let walker = data.things.find_index(b"Walker").unwrap();
    let made = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    list.objects[made].position = [101.3, 57.8, 0.0];
    let module = pathfind::ai_module(&list, made).unwrap();
    let ai = |list: &ObjectList| match &list.objects[made].modules[module].state {
        ModuleState::Ai(ai) => ai.as_ref().clone(),
        _ => unreachable!(),
    };
    let ModuleState::Ai(state) = &mut list.objects[made].modules[module].state else {
        unreachable!();
    };
    state.attitude = 1;

    ai_move_to_position(
        &mut list,
        &mut ctx,
        made,
        module,
        [73.0, 42.0, 0.0],
        CommandSource::Script,
    )
    .unwrap();
    let state = ai(&list).machine.unwrap();
    assert!(matches!(state.state, AiStateId::MoveTo(_)));

    // Its first update, on frame 1, enters the attack move, heading for
    // the goal the move had, with its retries, from the AI; the old
    // state's update goes on, and the path asked for again is found on
    // that frame, after the updates.
    for _ in 0..2 {
        let err = update_objects(&mut list, &mut ctx);
        assert!(err.is_ok(), "{err:?}");
    }
    let state = ai(&list);
    let machine = state.machine.clone().unwrap();
    let AiStateId::AttackMoveTo(attack) = machine.state else {
        panic!("not attack moving: {:?}", machine.state);
    };
    assert_eq!(machine.goal_position, attack.move_to.goal_position);
    assert_eq!(attack.retry_count, 5);
    assert_eq!(attack.frame_to_sleep_until, 0);
    assert_eq!(attack.command_source, CommandSource::Ai);
    assert_eq!(state.last_command_source, CommandSource::Ai);
    assert!(state.is_moving());
    assert!(list.pathfinder.queue.is_empty());
    assert!(!state.waiting_for_path);
    assert_eq!(state.path_timestamp, 1);

    // Its next update looks for a mood target every frame and finds no
    // one to attack.
    let err = update_objects(&mut list, &mut ctx);
    assert!(err.is_ok(), "{err:?}");
}

#[test]
fn an_attack_move_stops_to_attack_what_it_finds() {
    use iron_dunes_logic::ai::moving::ai_attack_move_to_position;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let spotter = data.things.find_index(b"Spotter").unwrap();
    let shooter = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [140.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[shooter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let goal = [300.0, 100.0, 0.0];
    ai_attack_move_to_position(
        &mut list,
        &mut ctx,
        shooter,
        module,
        goal,
        CommandSource::Script,
    )
    .unwrap();
    let mut attacked = false;
    for _ in 0..200 {
        update_objects(&mut list, &mut ctx).unwrap();
        let state = last_ai(&list.objects[shooter]);
        let AiStateId::AttackMoveTo(attack_move) = &state.machine.as_ref().unwrap().state else {
            panic!("no longer attack moving");
        };
        if let Some(attack) = &attack_move.attack {
            assert_eq!(attack.goal, list.objects[enemy].id);
            attacked = true;
        }
    }
    assert!(attacked);
}

#[test]
fn a_guard_follows_the_aggressor_it_answers_instead_of_stopping_in_range() {
    use iron_dunes_logic::ai::guard::ai_guard;
    use iron_dunes_logic::body::{attempt_damage, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::module::{GuardMode, GuardStage, GuardTarget};
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_inner_modifier_ai = 1.0;
    data.ai_data.guard_inner_modifier_human = 1.0;
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    data.ai_data.guard_enemy_scan_rate = 5;
    data.ai_data.guard_enemy_return_scan_rate = 5;
    data.ai_data.guard_chase_unit_frames = 1000;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let spotter = data.things.find_index(b"Chaser").unwrap();
    let shooter = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [140.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[shooter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let guard_of = |list: &ObjectList| {
        let state = last_ai(&list.objects[shooter]);
        match &state.machine.as_ref().unwrap().state {
            AiStateId::Guard(guard) => guard.clone(),
            _ => panic!("no longer guarding"),
        }
    };
    let run = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frames| {
        for _ in 0..frames {
            pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
            update_objects(list, ctx).unwrap();
        }
    };

    set_position(&mut list, &ctx, enemy, [340.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let spot = GuardTarget::Position([100.0, 100.0, 0.0]);
    let source = CommandSource::Script;
    ai_guard(
        &mut list,
        &mut ctx,
        shooter,
        module,
        spot,
        GuardMode::Normal,
        source,
    )
    .unwrap();
    run(&mut list, &mut ctx, 60);
    assert_eq!(guard_of(&list).stage, GuardStage::Idle);
    let info = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1.0,
        kill: false,
        status_type: 0,
    };

    // An aggressor out of range is followed: `AIGuardAttackAggressorState`
    // builds its attack with `m_follow` (`AIGuard.cpp:840`), so the
    // approach goes on while the victim lives and can move, even in range
    // (`ea-AIStates.cpp:2759-2774`), and never drops into the aim state.
    let far = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    set_position(&mut list, &ctx, far, [220.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let info = DamageInfo {
        source: Some(far),
        ..info
    };
    attempt_damage(&mut list, &mut ctx, shooter, &info).unwrap();
    let far_id = list.objects[far].id;
    let (mut approached_in_range, mut aimed) = (false, false);
    for _ in 0..400 {
        run(&mut list, &mut ctx, 1);
        let guard = guard_of(&list);
        let Some(attack) = guard.attack.as_ref() else {
            continue;
        };
        if guard.stage != GuardStage::AttackAggressor || attack.goal != far_id {
            continue;
        }
        assert!(attack.follow, "the aggressor's attack follows");
        let [dx, dy, _] =
            [0, 1, 2].map(|i| list.objects[far].position[i] - list.objects[shooter].position[i]);
        let in_range = (dx * dx + dy * dy).sqrt() < 100.0;
        approached_in_range |=
            in_range && attack.stage == iron_dunes_logic::module::AttackStage::Approach;
        // The machine's default aim state runs once before the chase starts
        // from the guard spot; past that, only an ending approach could aim.
        aimed |= matches!(
            attack.stage,
            iron_dunes_logic::module::AttackStage::Aim
                | iron_dunes_logic::module::AttackStage::Fire
        ) && list.objects[shooter].position[0] > 110.0;
    }
    assert!(approached_in_range, "it went on approaching in range");
    assert!(
        !aimed,
        "a followed victim is never aimed at from the approach"
    );
}

#[test]
fn a_guard_returns_waits_attacks_what_comes_near_or_hits_it_and_comes_back() {
    use iron_dunes_logic::ai::guard::ai_guard;
    use iron_dunes_logic::body::{attempt_damage, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::module::{GuardMode, GuardStage, GuardTarget};
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_inner_modifier_ai = 1.0;
    data.ai_data.guard_inner_modifier_human = 1.0;
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    data.ai_data.guard_enemy_scan_rate = 5;
    data.ai_data.guard_enemy_return_scan_rate = 5;
    data.ai_data.guard_chase_unit_frames = 30;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let spotter = data.things.find_index(b"Chaser").unwrap();
    let shooter = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [140.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[shooter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let guard_of = |list: &ObjectList| {
        let state = last_ai(&list.objects[shooter]);
        match &state.machine.as_ref().unwrap().state {
            AiStateId::Guard(guard) => guard.clone(),
            _ => panic!("no longer guarding"),
        }
    };
    let run = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frames| {
        for _ in 0..frames {
            pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
            update_objects(list, ctx).unwrap();
        }
    };

    // With the enemy out of range, it comes back and waits.
    set_position(&mut list, &ctx, enemy, [340.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let spot = GuardTarget::Position([100.0, 100.0, 0.0]);
    let source = CommandSource::Script;
    let normal = GuardMode::Normal;
    ai_guard(&mut list, &mut ctx, shooter, module, spot, normal, source).unwrap();
    assert_eq!(guard_of(&list).stage, GuardStage::Return);
    run(&mut list, &mut ctx, 60);
    assert_eq!(guard_of(&list).stage, GuardStage::Idle);

    // Something coming near is attacked; once gone, it goes back to waiting.
    set_position(&mut list, &ctx, enemy, [120.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    run(&mut list, &mut ctx, 10);
    let guard = guard_of(&list);
    assert_eq!(guard.stage, GuardStage::Inner);
    assert_eq!(guard.attack.as_ref().unwrap().goal, list.objects[enemy].id);
    assert!(!list.objects[enemy].effectively_dead);
    // Beyond the guard's range the attack gives up and it returns.
    set_position(&mut list, &ctx, enemy, [340.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    run(&mut list, &mut ctx, 300);
    assert_eq!(guard_of(&list).stage, GuardStage::Idle);
    assert!(guard_of(&list).attack.is_none());

    // Looking only for flyers it finds no one near, but answers being hit.
    let flying = GuardMode::FlyingUnitsOnly;
    ai_guard(&mut list, &mut ctx, shooter, module, spot, flying, source).unwrap();
    run(&mut list, &mut ctx, 40);
    assert_eq!(guard_of(&list).stage, GuardStage::Idle);
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    set_position(&mut list, &ctx, enemy, [120.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let info = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: Some(enemy),
        amount: 1.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, shooter, &info).unwrap();
    let id = list.objects[enemy].id;
    let mut answered = false;
    for _ in 0..10 {
        run(&mut list, &mut ctx, 1);
        let guard = guard_of(&list);
        answered |= guard.stage == GuardStage::AttackAggressor && guard.nemesis == id;
    }
    assert!(answered);

    // A new order ends the guard.
    iron_dunes_logic::ai::hunt::ai_hunt(&mut list, &mut ctx, shooter, module, source).unwrap();
    assert!(matches!(
        last_ai(&list.objects[shooter])
            .machine
            .as_ref()
            .unwrap()
            .state,
        AiStateId::Hunt(_)
    ));
}

#[test]
fn caves_of_one_index_are_joined_and_taken_by_whoever_is_inside() {
    use iron_dunes_logic::ai::deliver::ai_exit;
    use iron_dunes_logic::ai::moving::ai_enter;
    use iron_dunes_logic::contain::try_to_set_cave_index;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::upgrade::on_build_complete;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let neutral = players.players[0].default_team;
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let set_position = iron_dunes_logic::object::set_position;
    let (grotto, trooper) = (
        data.things.find_index(b"Grotto").unwrap(),
        data.things.find_index(b"Trooper").unwrap(),
    );
    let near = new_object(&mut list, &mut ctx, grotto, neutral, 0).unwrap();
    let far = new_object(&mut list, &mut ctx, grotto, neutral, 0).unwrap();
    let apart = new_object(&mut list, &mut ctx, grotto, neutral, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, trooper, mine, 0).unwrap();
    set_position(&mut list, &ctx, near, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, far, [400.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, apart, [400.0, 300.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 200.0, 0.0]).unwrap();
    for cave in [near, far, apart] {
        on_build_complete(&mut list, cave, &mut ctx).unwrap();
    }
    assert_eq!(list.cave_trackers.len(), 3);
    assert_eq!(list.cave_trackers[2].as_ref().unwrap().tunnel_ids.len(), 3);

    // Another index, while no one is inside: the cave leaves the others.
    try_to_set_cave_index(&mut list, &mut ctx, apart, 4).unwrap();
    let apart_id = list.objects[apart].id;
    assert_eq!(list.cave_trackers[2].as_ref().unwrap().tunnel_ids.len(), 2);
    assert_eq!(
        list.cave_trackers[4].as_ref().unwrap().tunnel_ids,
        [apart_id]
    );

    partition::update(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let run = |list: &mut ObjectList,
               ctx: &mut NewObjectContext<'_>,
               frames: u32,
               done: &dyn Fn(&ObjectList) -> bool| {
        for _ in 0..frames {
            let frame = ctx.frame;
            pathfind::process_pathfind_queue(list, ctx, frame).unwrap();
            partition::update(list, ctx).unwrap();
            update_objects(list, ctx).unwrap();
            if done(list) {
                return true;
            }
        }
        false
    };
    run(&mut list, &mut ctx, 2, &|_| false);

    // The first one in takes all the joined caves for its player, not the one
    // of another index.
    let source = CommandSource::Script;
    ai_enter(&mut list, &mut ctx, unit, module, near, source).unwrap();
    assert!(run(&mut list, &mut ctx, 900, &|l| l.objects[unit]
        .contained_by
        .is_some()));
    let (neutral, mine) = (neutral.unwrap(), mine.unwrap());
    assert_eq!(list.cave_trackers[2].as_ref().unwrap().contained, [unit]);
    assert_eq!(list.objects[near].team, mine);
    assert_eq!(list.objects[far].team, mine);
    assert_eq!(list.objects[apart].team, neutral);

    // No change of index with someone inside.
    try_to_set_cave_index(&mut list, &mut ctx, far, 4).unwrap();
    assert_eq!(list.cave_trackers[2].as_ref().unwrap().tunnel_ids.len(), 2);

    // Out again, and they all go back.
    ai_exit(&mut list, &mut ctx, unit, module).unwrap();
    assert!(run(&mut list, &mut ctx, 30, &|l| l.objects[unit]
        .contained_by
        .is_none()));
    assert!(list.cave_trackers[2].as_ref().unwrap().contained.is_empty());
    assert_eq!(list.objects[near].team, neutral);
    assert_eq!(list.objects[far].team, neutral);
}

#[test]
fn a_tunnel_system_holds_and_heals_who_enters_until_the_last_tunnel_caves_in() {
    use iron_dunes_logic::ai::deliver::ai_exit;
    use iron_dunes_logic::ai::moving::ai_enter;
    use iron_dunes_logic::body::{health, max_health};
    use iron_dunes_logic::destroy::destroy_object;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let team = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 0,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let set_position = iron_dunes_logic::object::set_position;
    let (warren, trooper) = (
        data.things.find_index(b"Warren").unwrap(),
        data.things.find_index(b"Trooper").unwrap(),
    );
    let first = new_object(&mut list, &mut ctx, warren, team, 0).unwrap();
    let second = new_object(&mut list, &mut ctx, warren, team, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, trooper, team, 0).unwrap();
    let unit_id = list.objects[unit].id;
    set_position(&mut list, &ctx, first, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, second, [400.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let run = |list: &mut ObjectList,
               ctx: &mut NewObjectContext<'_>,
               frames: u32,
               done: &dyn Fn(&ObjectList) -> bool| {
        for _ in 0..frames {
            let frame = ctx.frame;
            pathfind::process_pathfind_queue(list, ctx, frame).unwrap();
            partition::update(list, ctx).unwrap();
            update_objects(list, ctx).unwrap();
            if done(list) {
                return true;
            }
        }
        false
    };
    run(&mut list, &mut ctx, 2, &|_| false);
    let source = CommandSource::Script;

    // No room at all: it stays where it was told nothing.
    ai_enter(&mut list, &mut ctx, unit, module, first, source).unwrap();
    assert!(!matches!(
        last_ai(&list.objects[unit]).machine.as_ref().unwrap().state,
        AiStateId::Enter(_)
    ));

    // With room, it walks in and is held, on the system's list.
    ctx.max_tunnel_capacity = 10;
    ai_enter(&mut list, &mut ctx, unit, module, first, source).unwrap();
    assert!(run(&mut list, &mut ctx, 900, &|l| l.objects[unit]
        .contained_by
        .is_some()));
    assert_eq!(list.objects[unit].contained_by, Some(first));
    let inside = |ctx: &NewObjectContext<'_>| {
        ctx.players.players[1]
            .tunnel_system
            .as_ref()
            .unwrap()
            .contained
            .clone()
    };
    assert_eq!(inside(&ctx), [unit]);
    assert_ne!(list.objects[unit].disabled_mask, 0);

    // Inside, it heals at a share of its health each frame.
    let hurt = max_health(&list.objects[unit]) / 2.0;
    let info = iron_dunes_logic::body::DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: hurt,
        kill: false,
        status_type: 0,
    };
    iron_dunes_logic::body::attempt_damage(&mut list, &mut ctx, unit, &info).unwrap();
    assert_eq!(health(&list.objects[unit]), hurt);
    run(&mut list, &mut ctx, 5, &|_| false);
    assert!(health(&list.objects[unit]) > hurt);

    // When the tunnel it came in by goes, it came in by the other.
    destroy_object(&mut list, &mut ctx, first).unwrap();
    assert_eq!(list.objects[unit].contained_by, Some(second));
    assert_eq!(inside(&ctx), [unit]);

    // It comes out of whichever it is told to.
    ai_exit(&mut list, &mut ctx, unit, module).unwrap();
    assert!(run(&mut list, &mut ctx, 30, &|l| l.objects[unit]
        .contained_by
        .is_none()));
    assert!(inside(&ctx).is_empty());
    assert_eq!(list.objects[unit].disabled_mask, 0);

    // Back in; the last tunnel going takes everyone inside with it.
    ai_enter(&mut list, &mut ctx, unit, module, second, source).unwrap();
    assert!(run(&mut list, &mut ctx, 900, &|l| l.objects[unit]
        .contained_by
        .is_some()));
    destroy_object(&mut list, &mut ctx, second).unwrap();
    assert!(inside(&ctx).is_empty());
    assert!(list.objects[unit].contained_by.is_none());
    assert!(ctx.players.players[1]
        .tunnel_system
        .as_ref()
        .unwrap()
        .tunnel_ids
        .is_empty());
    run(&mut list, &mut ctx, 2, &|_| false);
    assert_eq!(list.find(unit_id), None);
}

#[test]
fn a_team_hunts_with_a_weapon_button_until_someone_else_gives_an_order() {
    use iron_dunes_logic::ai::hunt::ai_hunt;
    use iron_dunes_logic::command_button::team_hunt_with_command_button;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::weapon::WeaponLock;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let team = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let hunter = data.things.find_index(b"Hunter").unwrap();
    let unit = new_object(&mut list, &mut ctx, hunter, team, 0).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, unit, [100.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let hunt_module = list.objects[unit]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::CommandButtonHunt { .. }))
        .unwrap();
    let ai_module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let button_of = |list: &ObjectList| match list.objects[unit].modules[hunt_module].state {
        ModuleState::CommandButtonHunt { button } => button,
        _ => unreachable!("a command button hunt"),
    };
    let rifle = data.commands.find_button(b"Command_HuntRifle").unwrap();
    let stop = data.commands.find_button(b"Command_HuntStop").unwrap();
    let team = team.unwrap();

    // A button that does not hunt changes nothing.
    team_hunt_with_command_button(&mut list, &mut ctx, team, stop).unwrap();
    assert_eq!(button_of(&list), None);

    // The weapon button sets it hunting with that weapon, locked.
    team_hunt_with_command_button(&mut list, &mut ctx, team, rifle).unwrap();
    assert_eq!(button_of(&list), Some(rifle));
    assert_eq!(
        last_ai(&list.objects[unit]).last_command_source,
        CommandSource::Ai
    );
    assert!(matches!(
        last_ai(&list.objects[unit]).machine.as_ref().unwrap().state,
        AiStateId::Hunt(_)
    ));
    let lock = |list: &ObjectList| {
        let set = &list.objects[unit].weapon_set;
        (set.current, set.lock)
    };
    assert_eq!(lock(&list), (1, WeaponLock::Temporarily));
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(button_of(&list), Some(rifle));

    // An order from a script ends the hunt at its next update.
    ai_hunt(&mut list, &mut ctx, unit, ai_module, CommandSource::Script).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(button_of(&list), None);
}

#[test]
fn a_unit_that_can_be_repulsed_flees_a_threat_then_wanders_until_the_next() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::AiStateId;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.repulsed_distance = 40.0;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 81,
        height: 81,
        data: vec![0; 81 * 81],
        boundaries: vec![(80, 80)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: true,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let set_position = iron_dunes_logic::object::set_position;
    let bystander = data.things.find_index(b"Bystander").unwrap();
    let spotter = data.things.find_index(b"Spotter").unwrap();
    let unit = new_object(&mut list, &mut ctx, bystander, mine, 0).unwrap();
    let threat = new_object(&mut list, &mut ctx, spotter, theirs, 0).unwrap();
    set_position(&mut list, &ctx, unit, [400.0, 400.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, threat, [440.0, 400.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let run = |list: &mut ObjectList,
               ctx: &mut NewObjectContext<'_>,
               done: &dyn Fn(&ObjectList) -> bool| {
        for _ in 0..600 {
            let frame = ctx.frame;
            pathfind::process_pathfind_queue(list, ctx, frame).unwrap();
            partition::update(list, ctx).unwrap();
            update_objects(list, ctx).unwrap();
            if done(list) {
                return true;
            }
        }
        false
    };
    let state_is = |list: &ObjectList, f: fn(&AiStateId) -> bool| {
        f(&last_ai(&list.objects[unit]).machine.as_ref().unwrap().state)
    };
    let fleeing = |s: &AiStateId| matches!(s, AiStateId::MoveAwayFromRepulsors(_));
    let wandering = |s: &AiStateId| matches!(s, AiStateId::WanderInPlace(_));

    // It sees the threat while idle and runs, away from it, past what it can
    // see and the repulsed distance as near as the path's last cell allows.
    assert!(run(&mut list, &mut ctx, &|l| state_is(l, fleeing)));
    assert_eq!(
        last_ai(&list.objects[unit]).repulsors[0],
        list.objects[threat].id
    );
    assert!(last_ai(&list.objects[unit]).is_safe_path);
    assert!(run(&mut list, &mut ctx, &|l| state_is(l, wandering)));
    let at = list.objects[unit].position;
    let (dx, dy) = (at[0] - 440.0, at[1] - 400.0);
    assert!((dx * dx + dy * dy).sqrt() > 90.0, "still near, at {at:?}");

    // Out of its sight it stays; brought near, it runs again.
    let there = [at[0] + 30.0, at[1], 0.0];
    set_position(&mut list, &ctx, threat, there).unwrap();
    assert!(run(&mut list, &mut ctx, &|l| state_is(l, fleeing)));
}

#[test]
fn a_team_shares_its_units_among_its_own_transports() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::AiStateId;
    use iron_dunes_logic::reinforce::do_create_reinforcements;
    use iron_dunes_logic::script_actions::do_load_all_transports;
    use iron_dunes_logic::team::CreateUnitsInfo;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    use iron_dunes_map::terrain_logic::Waypoint;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let waypoints = [Waypoint {
        id: 1,
        name: b"Rally".to_vec(),
        location: [300.0, 300.0, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links: Vec::new(),
    }];
    let walking = players.players[1].default_team.unwrap();
    let full = players.players[0].default_team.unwrap();
    let full_name = teams.prototypes[teams.teams[full].prototype].name.clone();
    let proto = teams.teams[full].prototype;
    let info = &mut teams.prototypes[proto].template;
    info.team_starts_full = true;
    info.units_info = vec![
        CreateUnitsInfo {
            min_units: 3,
            max_units: 3,
            unit_thing_name: b"Trooper".to_vec(),
        },
        CreateUnitsInfo {
            min_units: 1,
            max_units: 1,
            unit_thing_name: b"TroopTruck".to_vec(),
        },
    ];
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let set_position = iron_dunes_logic::object::set_position;
    let (trooper, truck) = (
        data.things.find_index(b"Trooper").unwrap(),
        data.things.find_index(b"TroopTruck").unwrap(),
    );

    // Five walk toward the two trucks, whose two slots each leave one out.
    let trucks = [
        new_object(&mut list, &mut ctx, truck, Some(walking), 0).unwrap(),
        new_object(&mut list, &mut ctx, truck, Some(walking), 0).unwrap(),
    ];
    let mut troopers = Vec::new();
    for i in 0..5 {
        let made = new_object(&mut list, &mut ctx, trooper, Some(walking), 0).unwrap();
        set_position(&mut list, &ctx, made, [100.0 + 20.0 * i as f32, 100.0, 0.0]).unwrap();
        troopers.push(made);
    }
    set_position(&mut list, &ctx, trucks[0], [100.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, trucks[1], [200.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    do_load_all_transports(&mut list, &mut ctx, walking).unwrap();
    let goal_of = |list: &ObjectList, unit: usize| match &last_ai(&list.objects[unit])
        .machine
        .as_ref()
        .unwrap()
        .state
    {
        AiStateId::Enter(enter) => Some(enter.goal),
        _ => None,
    };
    let goals: Vec<_> = troopers.iter().map(|&t| goal_of(&list, t)).collect();
    let bound_for = |truck: usize| {
        let id = Some(list.objects[truck].id);
        goals.iter().filter(|&&goal| goal == id).count()
    };
    assert_eq!((bound_for(trucks[0]), bound_for(trucks[1])), (2, 2));
    assert_eq!(goals.iter().filter(|goal| goal.is_none()).count(), 1);

    // A team that starts full is simply put in, as far as there is room.
    do_create_reinforcements(&mut list, &mut ctx, &full_name, b"Rally").unwrap();
    let members = ctx.teams.teams[full].members.clone();
    let inside = members
        .iter()
        .filter(|&&m| list.objects[m].contained_by.is_some())
        .count();
    assert_eq!(members.len(), 4);
    assert_eq!(inside, 2);
}

#[test]
fn a_team_attack_takes_the_closest_member_of_the_victim_team_in_turn() {
    use iron_dunes_logic::ai::hunt::ai_attack_team;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let spotter = data.things.find_index(b"Spotter").unwrap();
    let shooter = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [140.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[shooter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let other = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    set_position(&mut list, &ctx, other, [90.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let victims = theirs.unwrap();
    let source = CommandSource::Script;
    ai_attack_team(&mut list, &mut ctx, shooter, module, victims, 1000, source).unwrap();
    let goal = |list: &ObjectList| {
        let state = last_ai(&list.objects[shooter]);
        match &state.machine.as_ref().unwrap().state {
            AiStateId::Hunt(hunt) => hunt.attack.as_ref().map(|a| a.goal),
            _ => None,
        }
    };
    // The closest first, then the other once that is gone, then idle.
    assert_eq!(goal(&list), Some(list.objects[other].id));
    iron_dunes_logic::destroy::destroy_object(&mut list, &mut ctx, other).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(goal(&list), Some(list.objects[enemy].id));
    iron_dunes_logic::destroy::destroy_object(&mut list, &mut ctx, enemy).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    assert!(matches!(
        last_ai(&list.objects[shooter])
            .machine
            .as_ref()
            .unwrap()
            .state,
        AiStateId::Idle
    ));
}

/// `AIAttackSquadState::chooseVictim` by difficulty
/// (`reference/ea-AIStates.cpp:5964-6018`): the controlling player's
/// difficulty picks the victim, a player's order is hard and
/// `ChooseVictimAlwaysUsesNormal` normal. Easy draws a random selectable
/// member, normal takes the closest and hard the squad's first.
#[test]
fn a_team_attacks_victim_follows_the_difficulty() {
    use iron_dunes_logic::ai::hunt::ai_attack_team;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::player::{
        PlayerType, Relationship, DIFFICULTY_EASY, DIFFICULTY_HARD, DIFFICULTY_NORMAL,
    };
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    // (difficulty, source) -> (victim, the far first member, the near second
    // member, the draw a random pick would make).
    let run = |difficulty: i32, source: CommandSource| {
        let Game {
            mut data,
            mut players,
            mut teams,
        } = new_game(false);
        players.players[1]
            .relations
            .insert(0, Relationship::Enemies);
        // The sides' only player is made human; this one is a computer.
        players.players[1].set_player_type(PlayerType::Computer, false, false);
        players.players[1].ai.as_mut().unwrap().difficulty = difficulty;
        let height_map = WorldHeightMap {
            width: 41,
            height: 41,
            data: vec![0; 41 * 41],
            boundaries: vec![(40, 40)],
            ..WorldHeightMap::default()
        };
        let terrain = Terrain::new(&height_map, &[], false);
        let mut list = ObjectList::default();
        list.partition.init(&data.global_data, Some(&terrain));
        let (mine, theirs) = (
            players.players[1].default_team,
            players.players[0].default_team,
        );
        let mut random = Random::new(1);
        let mut keys = std::mem::take(&mut data.name_keys);
        let mut ctx = NewObjectContext {
            things: &data.things,
            locomotors: &data.locomotors,
            players: &mut players,
            teams: &mut teams,
            name_keys: &mut keys,
            random: &mut random,
            enable_repulsors: false,
            frame: 0,
            base_regen_health_percent_per_second: 0.0,
            force_idle_frames: 0,
            base_value_per_supply_box: 100,
            max_tunnel_capacity: 10,
            upgrades: &data.upgrades,
            commands: &data.commands,
            ai_data: &data.ai_data,
            weapons: &data.weapons,
            ocls: &data.ocls,
            fx_lists: &data.fx_lists,
            crates: &data.crates,
            ranks: &data.ranks,
            special_powers: &data.special_powers,
            sciences: &data.sciences,
            armors: &data.armor,
            player_templates: &data.player_templates,
            body: BodyGlobals::new(&data.global_data),
            minefield: MinefieldGlobals::new(&data.global_data),
            terrain: Some(&terrain),
            art: None,
        };
        pathfind::new_map(&mut list, &ctx);
        let rookie = data.things.find_index(b"Rookie").unwrap();
        let spotter = data.things.find_index(b"Spotter").unwrap();
        let shooter = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
        let near = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
        let set_position = iron_dunes_logic::object::set_position;
        set_position(&mut list, &ctx, shooter, [100.0, 100.0, 0.0]).unwrap();
        set_position(&mut list, &ctx, near, [90.0, 100.0, 0.0]).unwrap();
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        let module = list.objects[shooter]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
            .unwrap();
        // The team lists its newest member first, as the squad does.
        let far = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
        set_position(&mut list, &ctx, far, [140.0, 100.0, 0.0]).unwrap();
        // getLiveObjects keeps only what can be selected.
        for victim in [near, far] {
            list.objects[victim].is_selectable = true;
        }
        partition::update(&mut list, &mut ctx).unwrap();
        let mut draw = ctx.random.clone();
        let draw = draw.inclusive_i32(0, 1);
        let victims = theirs.unwrap();
        ai_attack_team(&mut list, &mut ctx, shooter, module, victims, 1000, source).unwrap();
        let state = last_ai(&list.objects[shooter]);
        let goal = match &state.machine.as_ref().unwrap().state {
            AiStateId::Hunt(hunt) => hunt.attack.as_ref().map(|a| a.goal),
            _ => None,
        };
        let id = |o: usize| list.objects[o].id;
        (goal, id(far), id(near), draw)
    };
    let (goal, _, near, _) = run(DIFFICULTY_NORMAL, CommandSource::Script);
    assert_eq!(goal, Some(near));
    // Hard, or a player's order at any difficulty: the squad's first member.
    let (goal, far, _, _) = run(DIFFICULTY_HARD, CommandSource::Script);
    assert_eq!(goal, Some(far));
    let (goal, far, _, _) = run(DIFFICULTY_NORMAL, CommandSource::Player);
    assert_eq!(goal, Some(far));
    // Easy: GameLogicRandomValue(0, 1) over the squad's live members.
    let (goal, far, near, draw) = run(DIFFICULTY_EASY, CommandSource::Script);
    assert_eq!(goal, Some(if draw == 0 { far } else { near }));
}

/// `AIAttackSquadState::chooseVictim` at the normal difficulty filters with
/// `PartitionFilterAcceptOnSquad`, which refuses what is effectively dead
/// (`ea-PartitionManager.cpp:5265-5268`). MD_CHI02 at 485: terrorists whose
/// attack ended picked a dying squad member, failed at once and drew a second
/// idle offset; retail's took the next living one.
#[test]
fn a_team_attack_passes_over_a_closer_member_that_is_effectively_dead() {
    use iron_dunes_logic::ai::hunt::ai_attack_team;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let spotter = data.things.find_index(b"Spotter").unwrap();
    let shooter = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [140.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[shooter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let other = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    set_position(&mut list, &ctx, other, [90.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    // The closer member is dying: killed, not yet destroyed.
    list.objects[other].effectively_dead = true;
    let victims = theirs.unwrap();
    let source = CommandSource::Script;
    ai_attack_team(&mut list, &mut ctx, shooter, module, victims, 1000, source).unwrap();
    let state = last_ai(&list.objects[shooter]);
    let goal = match &state.machine.as_ref().unwrap().state {
        AiStateId::Hunt(hunt) => hunt.attack.as_ref().map(|a| a.goal),
        _ => None,
    };
    assert_eq!(goal, Some(list.objects[enemy].id));
}

#[test]
fn a_group_marches_in_columns_along_a_ground_path_around_a_ridge() {
    use iron_dunes_logic::ai::group::group_move_to_position;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::pathfind::search::find_ground_path;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.min_distance_for_group = 100.0;
    data.ai_data.distance_requires_group = 500.0;
    // A ridge of cliffs from the south edge up to y = 500, with open land to
    // its north, and a walled box in the north east.
    let flip_state_width = (81 + 7) / 8;
    let mut cell_cliff_state = vec![0u8; 81 * flip_state_width as usize];
    let mut cliff = |x: usize, y: usize| {
        cell_cliff_state[y * flip_state_width as usize + (x >> 3)] |= 1 << (x & 7);
    };
    for y in 0..50 {
        for x in 25..28 {
            cliff(x, y);
        }
    }
    for i in 55..76 {
        for (x, y) in [(i, 55), (i, 75), (55, i), (75, i)] {
            cliff(x, y);
        }
    }
    let height_map = WorldHeightMap {
        width: 81,
        height: 81,
        data: vec![0; 81 * 81],
        boundaries: vec![(80, 80)],
        flip_state_width,
        cell_cliff_state,
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let team = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let from = [130.0, 100.0, 0.0];
    let goal = [500.0, 100.0, 0.0];
    // The shared path goes over the end of the ridge, a path's width clear.
    let path = find_ground_path(&mut list, &ctx, from, goal, 6, false)
        .unwrap()
        .unwrap();
    assert!(path.is_optimized);
    let mut node = path.first();
    let mut north = 0.0f32;
    while let Some(at) = node {
        north = north.max(path.nodes[at].position[1]);
        node = path.nodes[at].next_optimized;
    }
    assert!(north >= 500.0, "{north}");
    assert_eq!(path.nodes[path.first().unwrap()].position, from);
    // A goal with no way to it has no path, and the search can go again.
    let walled = [650.0, 650.0, 0.0];
    assert!(find_ground_path(&mut list, &ctx, from, walled, 6, false)
        .unwrap()
        .is_none());
    assert!(find_ground_path(&mut list, &ctx, from, goal, 6, false)
        .unwrap()
        .is_some());

    let rookie = data.things.find_index(b"Rookie").unwrap();
    let mut group = Vec::new();
    for i in 0..8 {
        let unit = new_object(&mut list, &mut ctx, rookie, team, 0).unwrap();
        let at = [100.0 + i as f32 * 10.0, 100.0, 0.0];
        iron_dunes_logic::object::set_position(&mut list, &ctx, unit, at).unwrap();
        group.push(unit);
    }
    partition::update(&mut list, &mut ctx).unwrap();
    group_move_to_position(&mut list, &mut ctx, &group, goal, CommandSource::Script).unwrap();
    let mut ends = Vec::new();
    for &unit in &group {
        let ai = last_ai(&list.objects[unit]);
        let machine = ai.machine.as_ref().unwrap();
        assert!(
            matches!(machine.state, AiStateId::FollowPath(_)),
            "{:?}",
            machine.state
        );
        assert!(machine.goal_path.len() > 1, "{:?}", machine.goal_path);
        // Each marches over the ridge's end.
        assert!(machine.goal_path.iter().any(|p| p[1] >= 480.0));
        let end = *machine.goal_path.last().unwrap();
        assert!(!ends.contains(&end), "{end:?} twice");
        ends.push(end);
    }
    // They spread over the columns at the goal, near it, on its side of the
    // ridge.
    for end in &ends {
        assert!(
            end[0] > 280.0 && (end[0] - goal[0]).abs() < 100.0,
            "{end:?}"
        );
        assert!((end[1] - goal[1]).abs() < 100.0, "{end:?}");
    }
    for _ in 0..30 {
        pathfind::process_pathfind_queue(&mut list, &mut ctx, 0).unwrap();
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }

    // Two together keep to a move each: too few to march.
    let (a, b) = (group[0], group[1]);
    let pair = [a, b];
    group_move_to_position(&mut list, &mut ctx, &pair, goal, CommandSource::Script).unwrap();
    let machine = last_ai(&list.objects[a]).machine.as_ref().unwrap();
    assert!(
        !matches!(machine.state, AiStateId::FollowPath(_)),
        "{:?}",
        machine.state
    );
}

#[test]
fn a_hunting_unit_attacks_the_closest_enemy_anywhere_then_goes_idle() {
    use iron_dunes_logic::ai::hunt::ai_hunt;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let spotter = data.things.find_index(b"Spotter").unwrap();
    let shooter = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [140.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[shooter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    // The hunt finds its victim far beyond sight, and attacks it within a
    // second.
    set_position(&mut list, &ctx, enemy, [340.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    ai_hunt(&mut list, &mut ctx, shooter, module, CommandSource::Script).unwrap();
    let mut attacked = false;
    for _ in 0..40 {
        update_objects(&mut list, &mut ctx).unwrap();
        let state = last_ai(&list.objects[shooter]);
        let AiStateId::Hunt(hunt) = &state.machine.as_ref().unwrap().state else {
            panic!("no longer hunting");
        };
        if let Some(attack) = &hunt.attack {
            assert_eq!(attack.goal, list.objects[enemy].id);
            attacked = true;
        }
    }
    assert!(attacked);
    // With the victim gone, it finds nothing at its next scan and goes idle.
    iron_dunes_logic::destroy::destroy_object(&mut list, &mut ctx, enemy).unwrap();
    for _ in 0..60 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    let state = last_ai(&list.objects[shooter]);
    assert!(matches!(
        state.machine.as_ref().unwrap().state,
        AiStateId::Idle
    ));
}

#[test]
fn a_hunt_scan_that_finds_no_one_ends_the_attack_of_a_dying_hunter() {
    // `AIHuntState::update` hands its sub-machine the scan's victim, null
    // when it finds no one (`ea-AIStates.cpp:7219`), and the object attack's
    // update then finds no victim and succeeds, into the sub-machine's idle
    // state and its `AIIdleState::onEnter` draw (`ea-AIStates.cpp:5596-5602`).
    // In 15-07-24 frame 10365 a dying Tank Hunter's scan found no one, since
    // a dead unit cannot attack, and retail drew that idle offset before the
    // AI's death check. The port took the cleared goal for a position attack
    // and kept attacking without the draw.
    use iron_dunes_logic::ai::hunt::ai_hunt;
    use iron_dunes_logic::body::{attempt_damage, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    use std::cell::RefCell;
    use std::rc::Rc;
    struct Sink(Rc<RefCell<Vec<u8>>>);
    impl std::io::Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let spotter = data.things.find_index(b"Spotter").unwrap();
    let hunter = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, hunter, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [340.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[hunter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_hunt(&mut list, &mut ctx, hunter, module, CommandSource::Script).unwrap();
    let hunt_of = |list: &ObjectList| match &last_ai(&list.objects[hunter])
        .machine
        .as_ref()
        .unwrap()
        .state
    {
        AiStateId::Hunt(hunt) => Some((hunt.next_enemy_scan_time, hunt.attack.is_some())),
        _ => None,
    };
    // Hunt until a scan has found the enemy, then on to the next scan.
    while !hunt_of(&list).expect("hunting").1 {
        update_objects(&mut list, &mut ctx).unwrap();
        assert!(ctx.frame < 100, "no attack");
    }
    while ctx.frame < hunt_of(&list).expect("hunting").0 {
        update_objects(&mut list, &mut ctx).unwrap();
        assert!(hunt_of(&list).expect("hunting").1, "the attack ended early");
    }
    // The hunter dies just before that scan.
    let info = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: Some(enemy),
        amount: 1000.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, hunter, &info).unwrap();
    assert!(list.objects[hunter].effectively_dead);
    let log = Rc::new(RefCell::new(Vec::new()));
    iron_dunes_core::random::install_logic_rng_log(Sink(log.clone()));
    update_objects(&mut list, &mut ctx).unwrap();
    iron_dunes_core::random::take_logic_rng_log();
    let log = String::from_utf8(log.borrow().clone()).unwrap();
    let idle_draws = log
        .lines()
        .filter(|line| line.contains("(0 - 60)") && line.contains("hunt.rs"))
        .count();
    assert_eq!(idle_draws, 1, "{log}");
}

#[test]
fn a_chinook_in_flight_moves_as_it_is_told() {
    use iron_dunes_logic::ai::moving::ai_move_to_position;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{CommandSource, ModuleState};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let launcher = data.things.find_index(b"Lifter").unwrap();
    let unit = new_object(&mut list, &mut ctx, launcher, mine, 0).unwrap();
    let at = [100.0, 100.0, 0.0];
    iron_dunes_logic::object::set_position(&mut list, &ctx, unit, at).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let goal = [200.0, 100.0, 0.0];
    ai_move_to_position(
        &mut list,
        &mut ctx,
        unit,
        module,
        goal,
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..30 {
        pathfind::process_pathfind_queue(&mut list, &mut ctx, 0).unwrap();
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert!(list.objects[unit].position[0] > 100.0);
}

#[test]
fn a_deploy_style_unit_moves_while_it_is_ready_to_move() {
    use iron_dunes_logic::ai::moving::ai_move_to_position;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{CommandSource, ModuleState};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let launcher = data.things.find_index(b"Launcher").unwrap();
    let unit = new_object(&mut list, &mut ctx, launcher, mine, 0).unwrap();
    let at = [100.0, 100.0, 0.0];
    iron_dunes_logic::object::set_position(&mut list, &ctx, unit, at).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let goal = [200.0, 100.0, 0.0];
    ai_move_to_position(
        &mut list,
        &mut ctx,
        unit,
        module,
        goal,
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..30 {
        pathfind::process_pathfind_queue(&mut list, &mut ctx, 0).unwrap();
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert!(list.objects[unit].position[0] > 100.0);
}

#[test]
fn a_chinook_lands_for_a_rider_takes_off_and_keeps_an_order_until_it_has() {
    use iron_dunes_logic::ai::deliver::ai_exit;
    use iron_dunes_logic::ai::moving::{ai_enter, ai_move_to_position};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{ChinookFlightStatus, CommandSource, ModuleState};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let trooper = data.things.find_index(b"Trooper").unwrap();
    let airlifter = data.things.find_index(b"Airlifter").unwrap();
    let chinook = new_object(&mut list, &mut ctx, airlifter, mine, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, trooper, mine, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, chinook, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [150.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let ai_of = |list: &ObjectList, object: usize| {
        list.objects[object]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
            .unwrap()
    };
    let frame = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        pathfind::process_pathfind_queue(list, ctx, 0).unwrap();
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    frame(&mut list, &mut ctx);
    assert_eq!(
        last_ai(&list.objects[chinook]).chinook,
        Some(ChinookFlightStatus::Flying)
    );
    // Someone wanting in has it land, on the first update after.
    let module = ai_of(&list, unit);
    ai_enter(
        &mut list,
        &mut ctx,
        unit,
        module,
        chinook,
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..120 {
        frame(&mut list, &mut ctx);
        if last_ai(&list.objects[chinook]).chinook == Some(ChinookFlightStatus::Landed) {
            break;
        }
    }
    assert_eq!(
        last_ai(&list.objects[chinook]).chinook,
        Some(ChinookFlightStatus::Landed)
    );
    assert!(!last_ai(&list.objects[chinook]).is_idle());
    let mut landed_when_entered = false;
    for _ in 0..600 {
        frame(&mut list, &mut ctx);
        if list.objects[unit].contained_by.is_some() {
            landed_when_entered = true;
            break;
        }
    }
    assert!(landed_when_entered);
    // With nobody waiting, it takes off again.
    for _ in 0..120 {
        frame(&mut list, &mut ctx);
        if last_ai(&list.objects[chinook]).chinook == Some(ChinookFlightStatus::Flying) {
            break;
        }
    }
    assert_eq!(
        last_ai(&list.objects[chinook]).chinook,
        Some(ChinookFlightStatus::Flying)
    );
    // Told to leave in the air, the rider has it land, and comes out on the
    // ground; the Chinook then takes off.
    let module = ai_of(&list, unit);
    ai_exit(&mut list, &mut ctx, unit, module).unwrap();
    for _ in 0..240 {
        frame(&mut list, &mut ctx);
        if list.objects[unit].contained_by.is_none() {
            break;
        }
    }
    assert_eq!(list.objects[unit].contained_by, None);
    for _ in 0..120 {
        frame(&mut list, &mut ctx);
        if last_ai(&list.objects[chinook]).chinook == Some(ChinookFlightStatus::Flying) {
            break;
        }
    }
    assert_eq!(
        last_ai(&list.objects[chinook]).chinook,
        Some(ChinookFlightStatus::Flying)
    );
    // An order on the ground waits for it to take off.
    let other = new_object(&mut list, &mut ctx, trooper, mine, 0).unwrap();
    set_position(&mut list, &ctx, other, [50.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let module = ai_of(&list, other);
    ai_enter(
        &mut list,
        &mut ctx,
        other,
        module,
        chinook,
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..120 {
        frame(&mut list, &mut ctx);
        if last_ai(&list.objects[chinook]).chinook == Some(ChinookFlightStatus::Landed) {
            break;
        }
    }
    assert_eq!(
        last_ai(&list.objects[chinook]).chinook,
        Some(ChinookFlightStatus::Landed)
    );
    let module = ai_of(&list, chinook);
    let goal = [260.0, 200.0, 0.0];
    ai_move_to_position(
        &mut list,
        &mut ctx,
        chinook,
        module,
        goal,
        CommandSource::Script,
    )
    .unwrap();
    assert!(last_ai(&list.objects[chinook]).chinook_pending.is_some());
    assert!(!last_ai(&list.objects[chinook]).is_idle());
    for _ in 0..120 {
        frame(&mut list, &mut ctx);
        if last_ai(&list.objects[chinook]).chinook == Some(ChinookFlightStatus::Flying) {
            break;
        }
    }
    frame(&mut list, &mut ctx);
    assert!(last_ai(&list.objects[chinook]).chinook_pending.is_none());
    assert_eq!(
        last_ai(&list.objects[chinook]).chinook,
        Some(ChinookFlightStatus::Flying)
    );
}

#[test]
fn a_computer_pilot_goes_for_a_vehicle_and_promotes_it() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::player::PlayerType;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_enemy_scan_rate = 10;
    data.ai_data.guard_enemy_return_scan_rate = 10;
    data.ai_data.guard_chase_unit_frames = 200;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    data.ai_data.guard_outer_modifier_human = 2.0;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let pilot = data.things.find_index(b"Pilot").unwrap();
    let truck = data.things.find_index(b"PromotedTruck").unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    ctx.players.players[1].player_type = PlayerType::Computer;
    let unit = new_object(&mut list, &mut ctx, pilot, mine, 0).unwrap();
    let vehicle = new_object(&mut list, &mut ctx, truck, mine, 0).unwrap();
    set_position(&mut list, &ctx, unit, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, vehicle, [280.0, 200.0, 0.0]).unwrap();
    pathfind::new_map(&mut list, &ctx);
    for _ in 0..600 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        if list.objects[vehicle].veterancy_level == 1 {
            break;
        }
    }
    assert_eq!(list.objects[vehicle].veterancy_level, 1);
    update_objects(&mut list, &mut ctx).unwrap();
    assert_ne!(
        list.objects[unit].status & iron_dunes_logic::object::OBJECT_STATUS_DESTROYED,
        0
    );
}

#[test]
fn an_unmanned_vehicle_is_disabled_and_neutral() {
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::script_actions::set_unmanned;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_enemy_scan_rate = 10;
    data.ai_data.guard_enemy_return_scan_rate = 10;
    data.ai_data.guard_chase_unit_frames = 200;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    data.ai_data.guard_outer_modifier_human = 2.0;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let truck = data.things.find_index(b"TroopTruck").unwrap();
    let unit = new_object(&mut list, &mut ctx, truck, mine, 0).unwrap();
    pathfind::new_map(&mut list, &ctx);
    partition::update(&mut list, &mut ctx).unwrap();
    set_unmanned(&mut list, &mut ctx, unit).unwrap();
    const UNMANNED: u32 = 1 << 5;
    assert_ne!(list.objects[unit].disabled_mask & UNMANNED, 0);
    assert_eq!(
        Some(list.objects[unit].team),
        ctx.players.players[0].default_team
    );
}

#[test]
fn a_hijacker_may_enter_only_what_it_could_hijack() {
    use iron_dunes_logic::ai::moving::ai_enter;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_enemy_scan_rate = 10;
    data.ai_data.guard_enemy_return_scan_rate = 10;
    data.ai_data.guard_chase_unit_frames = 200;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    data.ai_data.guard_outer_modifier_human = 2.0;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let set_position = iron_dunes_logic::object::set_position;
    let hijacker = data.things.find_index(b"Hijacker").unwrap();
    let truck = data.things.find_index(b"TroopTruck").unwrap();
    let theirs = ctx.players.players[0].default_team;
    let unit = new_object(&mut list, &mut ctx, hijacker, theirs, 0).unwrap();
    let target = new_object(&mut list, &mut ctx, truck, mine, 0).unwrap();
    set_position(&mut list, &ctx, unit, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, target, [260.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let entering = |list: &ObjectList| match &list.objects[unit].modules[module].state {
        ModuleState::Ai(ai) => matches!(ai.machine.as_ref().unwrap().state, AiStateId::Enter(_)),
        _ => false,
    };
    // Not its enemy, it could not hijack the truck, and has no slot in it.
    let source = CommandSource::Script;
    ai_enter(&mut list, &mut ctx, unit, module, target, source).unwrap();
    assert!(!entering(&list));
    // As its enemy, it could, so it may head for it.
    ctx.players.players[0]
        .relations
        .insert(1, Relationship::Enemies);
    ai_enter(&mut list, &mut ctx, unit, module, target, source).unwrap();
    assert!(entering(&list));
}

#[test]
fn a_cleaner_told_to_an_area_goes_cleans_it_and_gives_up_for_other_orders() {
    use iron_dunes_logic::ai::moving::ai_move_to_position;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::special_power::do_special_power_at_location;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let set_position = iron_dunes_logic::object::set_position;
    let cleaner = data.things.find_index(b"Cleaner").unwrap();
    let spill = data.things.find_index(b"Spill").unwrap();
    let unit = new_object(&mut list, &mut ctx, cleaner, mine, 0).unwrap();
    let neutral = ctx.players.players[0].default_team;
    let spill = new_object(&mut list, &mut ctx, spill, neutral, 0).unwrap();
    set_position(&mut list, &ctx, unit, [50.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, spill, [300.0, 200.0, 0.0]).unwrap();
    let step = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    let ai_at = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let range = |list: &ObjectList| {
        list.objects[unit]
            .modules
            .iter()
            .find_map(|m| match m.state {
                ModuleState::CleanupHazard { move_range, .. } => Some(move_range),
                _ => None,
            })
            .unwrap()
    };
    step(&mut list, &mut ctx);
    // Too far for its own scan, it ignores the spill until told.
    assert_eq!(iron_dunes_logic::body::health(&list.objects[spill]), 10.0);
    do_special_power_at_location(
        &mut list,
        &mut ctx,
        unit,
        b"CleanupSpot",
        [300.0, 200.0, 0.0],
    )
    .unwrap();
    assert_eq!(range(&list), 300.0);
    for _ in 0..1500 {
        step(&mut list, &mut ctx);
        if range(&list) == 0.0 {
            break;
        }
    }
    assert!(list.objects[spill].effectively_dead, "the spill is cleaned");
    assert_eq!(range(&list), 0.0, "the area is done");
    let [x, _, _] = list.objects[unit].position;
    assert!((x - 300.0).abs() < 25.0, "back at the area, at {x}");

    // Told again, a script's order calls it off.
    do_special_power_at_location(
        &mut list,
        &mut ctx,
        unit,
        b"CleanupSpot",
        [300.0, 200.0, 0.0],
    )
    .unwrap();
    ai_move_to_position(
        &mut list,
        &mut ctx,
        unit,
        ai_at,
        [100.0, 100.0, 0.0],
        CommandSource::Script,
    )
    .unwrap();
    step(&mut list, &mut ctx);
    assert_eq!(range(&list), 0.0);
}

#[test]
fn a_carrier_pays_for_and_builds_a_replacement_for_a_lost_jet() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let set_position = iron_dunes_logic::object::set_position;
    let carrier = data.things.find_index(b"ReplacingCarrier").unwrap();
    let carrier = new_object(&mut list, &mut ctx, carrier, mine, 0).unwrap();
    set_position(&mut list, &ctx, carrier, [100.0, 100.0, 0.0]).unwrap();
    ctx.players.players[1].money = 1000;
    ctx.players.players[1].can_build_units = true;
    ctx.minefield.min_low_energy_production_speed = 1.0;
    ctx.minefield.max_low_energy_production_speed = 1.0;
    let step = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    let carrier_id = list.objects[carrier].id;
    let jets = |list: &ObjectList| -> Vec<usize> {
        (0..list.objects.len())
            .filter(|&o| {
                list.objects[o].producer == carrier_id && !list.objects[o].effectively_dead
            })
            .collect()
    };
    for _ in 0..3 {
        step(&mut list, &mut ctx);
    }
    let first = jets(&list);
    assert_eq!(first.len(), 1);
    // Nothing is queued with the deck full, and no money goes.
    assert_eq!(ctx.players.players[1].money, 1000);

    iron_dunes_logic::body::attempt_damage(
        &mut list,
        &mut ctx,
        first[0],
        &iron_dunes_logic::body::DamageInfo {
            damage_type: 0,
            death_type: 0,
            source: None,
            amount: 1000.0,
            kill: true,
            status_type: 0,
        },
    )
    .unwrap();
    step(&mut list, &mut ctx);
    step(&mut list, &mut ctx);
    assert_eq!(ctx.players.players[1].money, 900, "the player pays");
    assert!(jets(&list).is_empty());
    let mut built = None;
    for _ in 0..60 {
        step(&mut list, &mut ctx);
        built = jets(&list).first().copied();
        if built.is_some() {
            break;
        }
    }
    let jet = built.expect("a replacement");
    assert_ne!(jet, first[0]);
    assert_eq!(ctx.players.players[1].money, 900, "only one is paid for");
    // It stands at the deck's height, with the space, and comes up from the
    // hangar's first creation point (these have no art, so the carrier's).
    let status = list.objects[jet].status;
    assert_ne!(status & (1 << 29), 0);
    let pos = list.objects[jet].position;
    assert_eq!((pos[0], pos[1]), (100.0, 100.0));
    for _ in 0..20 {
        step(&mut list, &mut ctx);
    }
    assert_eq!(jets(&list), [jet]);
    assert_eq!(ctx.players.players[1].money, 900);
}

#[test]
fn a_deploy_style_unit_unpacks_to_attack_and_packs_to_move() {
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
    use iron_dunes_logic::ai::moving::ai_move_to_position;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{CommandSource, DeployStage, ModuleState};
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_enemy_scan_rate = 10;
    data.ai_data.guard_enemy_return_scan_rate = 10;
    data.ai_data.guard_chase_unit_frames = 200;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    data.ai_data.guard_outer_modifier_human = 2.0;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let set_position = iron_dunes_logic::object::set_position;
    let rocketeer = data.things.find_index(b"Rocketeer").unwrap();
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let theirs = ctx.players.players[0].default_team;
    let unit = new_object(&mut list, &mut ctx, rocketeer, mine, 0).unwrap();
    let victim = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    set_position(&mut list, &ctx, unit, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, victim, [260.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let stage = |list: &ObjectList| match &list.objects[unit].modules[module].state {
        ModuleState::Ai(ai) => ai.deploy_stage,
        _ => unreachable!(),
    };
    let step = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    let health = |list: &ObjectList| iron_dunes_logic::body::health(&list.objects[victim]);
    let full = health(&list);
    // In range, it unpacks for a second before it can fire.
    ai_attack_object_with_max_shots(
        &mut list,
        &mut ctx,
        unit,
        module,
        victim,
        i32::MAX,
        CommandSource::Script,
    )
    .unwrap();
    step(&mut list, &mut ctx);
    step(&mut list, &mut ctx);
    assert_eq!(stage(&list), DeployStage::Deploy);
    for _ in 0..20 {
        step(&mut list, &mut ctx);
    }
    assert_eq!(stage(&list), DeployStage::Deploy);
    assert_eq!(health(&list), full);
    for _ in 0..12 {
        step(&mut list, &mut ctx);
    }
    assert_eq!(stage(&list), DeployStage::ReadyToAttack);
    for _ in 0..30 {
        step(&mut list, &mut ctx);
        if health(&list) < full {
            break;
        }
    }
    assert!(health(&list) < full);
    // Told to move, it packs up, and only then goes.
    ai_move_to_position(
        &mut list,
        &mut ctx,
        unit,
        module,
        [400.0, 200.0, 0.0],
        CommandSource::Script,
    )
    .unwrap();
    pathfind::process_pathfind_queue(&mut list, &mut ctx, 0).unwrap();
    step(&mut list, &mut ctx);
    pathfind::process_pathfind_queue(&mut list, &mut ctx, 0).unwrap();
    step(&mut list, &mut ctx);
    assert_eq!(stage(&list), DeployStage::Undeploy);
    let x = list.objects[unit].position[0];
    for _ in 0..20 {
        step(&mut list, &mut ctx);
    }
    assert_eq!(stage(&list), DeployStage::Undeploy);
    assert_eq!(list.objects[unit].position[0], x);
    for _ in 0..80 {
        step(&mut list, &mut ctx);
    }
    assert_eq!(stage(&list), DeployStage::ReadyToMove);
    assert!(list.objects[unit].position[0] > x + 10.0);
}

#[test]
fn a_tunnel_network_guard_returning_to_its_tunnel_goes_in_when_it_touches_it() {
    use iron_dunes_logic::ai::tunnel_guard::ai_guard_tunnel_network;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource, GuardMode, ModuleState};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let set_position = iron_dunes_logic::object::set_position;
    let warren = data.things.find_index(b"Warren").unwrap();
    let rat = data.things.find_index(b"TunnelRat").unwrap();
    let first = new_object(&mut list, &mut ctx, warren, mine, 0).unwrap();
    let second = new_object(&mut list, &mut ctx, warren, mine, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, rat, mine, 0).unwrap();
    set_position(&mut list, &ctx, first, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, second, [600.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 108.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_guard_tunnel_network(
        &mut list,
        &mut ctx,
        unit,
        module,
        GuardMode::Normal,
        CommandSource::Script,
    )
    .unwrap();
    // `OpenContain::onCollide` takes a rider whose `getEnterTarget` is the
    // container; in `AI_GUARD_TUNNEL_NETWORK` that is the machine's goal
    // object, which the return stage's `AIEnterState` sets to the tunnel.
    // Touching the tunnel, it goes in on the first collision pass instead
    // of waiting for the enter state to reach the door.
    assert!(matches!(
        &list.objects[unit].modules[module].state,
        ModuleState::Ai(ai) if matches!(
            &ai.machine.as_ref().unwrap().state,
            AiStateId::Guard(state) if state.tunnel_network
        )
    ));
    // Without this the enter state walks it in some fifteen frames later.
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(list.objects[unit].contained_by, Some(first));
}

#[test]
fn a_unit_guarding_a_tunnel_network_waits_inside_and_comes_out_for_its_nemesis() {
    use iron_dunes_logic::ai::tunnel_guard::ai_guard_tunnel_network;
    use iron_dunes_logic::body::{attempt_damage, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource, GuardMode, GuardStage, ModuleState};
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_enemy_scan_rate = 10;
    data.ai_data.guard_enemy_return_scan_rate = 10;
    data.ai_data.guard_chase_unit_frames = 200;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    data.ai_data.guard_outer_modifier_human = 2.0;
    // Wide enough that the far tunnel at x 600 is on the map: off it, an
    // object is in no partition cell and so shrouded for every player.
    let height_map = WorldHeightMap {
        width: 81,
        height: 41,
        data: vec![0; 81 * 41],
        boundaries: vec![(80, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let set_position = iron_dunes_logic::object::set_position;
    let warren = data.things.find_index(b"Warren").unwrap();
    let rat = data.things.find_index(b"TunnelRat").unwrap();
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let theirs = ctx.players.players[0].default_team;
    let first = new_object(&mut list, &mut ctx, warren, mine, 0).unwrap();
    let second = new_object(&mut list, &mut ctx, warren, mine, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, rat, mine, 0).unwrap();
    let raider = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    set_position(&mut list, &ctx, first, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, second, [600.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 160.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, raider, [600.0, 160.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_guard_tunnel_network(
        &mut list,
        &mut ctx,
        unit,
        module,
        GuardMode::Normal,
        CommandSource::Script,
    )
    .unwrap();
    let step = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    for _ in 0..400 {
        step(&mut list, &mut ctx);
        if list.objects[unit].contained_by.is_some() {
            break;
        }
    }
    // It goes into the nearest tunnel, and stays guarding.
    assert_eq!(list.objects[unit].contained_by, Some(first));
    for _ in 0..30 {
        step(&mut list, &mut ctx);
    }
    assert_eq!(list.objects[unit].contained_by, Some(first));
    let guard_state = |list: &ObjectList| match &list.objects[unit].modules[module].state {
        ModuleState::Ai(ai) => match &ai.machine.as_ref().unwrap().state {
            AiStateId::Guard(state) => Some((
                state.stage,
                state.tunnel_network,
                state.attack.as_ref().map(|a| a.goal),
            )),
            _ => None,
        },
        _ => None,
    };
    assert_eq!(guard_state(&list), Some((GuardStage::Idle, true, None)));
    // An enemy hits the far tunnel: it comes out there, to attack.
    let info = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: Some(raider),
        amount: 1.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, second, &info).unwrap();
    let raider_id = list.objects[raider].id;
    for _ in 0..60 {
        step(&mut list, &mut ctx);
        if guard_state(&list).is_some_and(|(_, _, goal)| goal == Some(raider_id)) {
            break;
        }
    }
    assert_eq!(list.objects[unit].contained_by, None);
    assert!(list.objects[unit].position[0] > 500.0);
    let (_, _, goal) = guard_state(&list).unwrap();
    assert_eq!(goal, Some(raider_id));
    // With it dead, it goes back in by what is now the nearest.
    let kill = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, raider, &kill).unwrap();
    for _ in 0..400 {
        step(&mut list, &mut ctx);
        if list.objects[unit].contained_by.is_some() {
            break;
        }
    }
    assert_eq!(list.objects[unit].contained_by, Some(second));
    assert!(guard_state(&list).is_some_and(|(_, tunnel, _)| tunnel));
}

#[test]
fn a_unit_guarding_inside_comes_out_in_a_hurry_for_its_tunnels_own_attack() {
    // `AITNGuardMachine::lookForInnerTarget` takes the tunnel's
    // `getAI()->getGoalObject()`, which for an armed tunnel attacking is its
    // victim; `AITNGuardIdleState::update` then calls `exitObjectInAHurry`,
    // whose `doQuickExit` follows [bone end, adjusted end] as the temporary
    // `AI_FOLLOW_EXITPRODUCTION_PATH` while the guard state stays current.
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
    use iron_dunes_logic::ai::tunnel_guard::ai_guard_tunnel_network;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource, GuardMode, GuardStage, ModuleState};
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    data.ai_data.guard_enemy_scan_rate = 10;
    data.ai_data.guard_enemy_return_scan_rate = 10;
    data.ai_data.guard_chase_unit_frames = 200;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    players.players[0]
        .relations
        .insert(1, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let set_position = iron_dunes_logic::object::set_position;
    let warren = data.things.find_index(b"ArmedWarren").unwrap();
    let rat = data.things.find_index(b"TunnelRat").unwrap();
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let theirs = ctx.players.players[0].default_team;
    let tunnel = new_object(&mut list, &mut ctx, warren, mine, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, rat, mine, 0).unwrap();
    set_position(&mut list, &ctx, tunnel, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [200.0, 240.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let ai_module = |list: &ObjectList, object: usize| {
        list.objects[object]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
            .unwrap()
    };
    let module = ai_module(&list, unit);
    ai_guard_tunnel_network(
        &mut list,
        &mut ctx,
        unit,
        module,
        GuardMode::Normal,
        CommandSource::Script,
    )
    .unwrap();
    let step = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    for _ in 0..400 {
        step(&mut list, &mut ctx);
        if list.objects[unit].contained_by.is_some() {
            break;
        }
    }
    assert_eq!(list.objects[unit].contained_by, Some(tunnel));
    for _ in 0..30 {
        step(&mut list, &mut ctx);
    }
    let machine = |list: &ObjectList| match &list.objects[unit].modules[module].state {
        ModuleState::Ai(ai) => ai.machine.clone().unwrap(),
        _ => unreachable!(),
    };
    assert!(matches!(
        &machine(&list).state,
        AiStateId::Guard(state) if state.stage == GuardStage::Idle && state.tunnel_network
    ));
    // The tunnel's own weapon takes on an enemy; nothing hits the tunnel.
    let raider = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    set_position(&mut list, &ctx, raider, [260.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let tunnel_ai = ai_module(&list, tunnel);
    ai_attack_object_with_max_shots(
        &mut list,
        &mut ctx,
        tunnel,
        tunnel_ai,
        raider,
        i32::MAX,
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..60 {
        step(&mut list, &mut ctx);
        if list.objects[unit].contained_by.is_none() {
            break;
        }
    }
    assert_eq!(list.objects[unit].contained_by, None);
    let machine = machine(&list);
    // The guard state is still current, under the temporary exit path.
    assert!(matches!(
        &machine.state,
        AiStateId::Guard(state) if state.tunnel_network
    ));
    let temporary = machine.temporary.as_ref().expect("a temporary exit path");
    assert!(temporary.follow.is_some());
    assert!(!temporary.is_move_to && !temporary.busy);
    assert_eq!(machine.goal_path.len(), 2);
}

#[test]
fn a_booby_trap_rides_on_its_victim_and_goes_off_for_enemies_and_at_death() {
    use iron_dunes_logic::body::{attempt_damage, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::sticky_bomb::{check_and_detonate, set_boobytrapped};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let trooper = data.things.find_index(b"Trooper").unwrap();
    let truck_template = data.things.find_index(b"TroopTruck").unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    let enemy = ctx.players.players[0].default_team;
    let trapped_bit = iron_dunes_data::weapon::OBJECT_STATUS_NAMES
        .iter()
        .position(|&name| name == "BOOBY_TRAPPED")
        .unwrap();
    let booby_trapped: u128 = 1 << trapped_bit;
    let truck = new_object(&mut list, &mut ctx, truck_template, mine, 0).unwrap();
    let friend = new_object(&mut list, &mut ctx, trooper, mine, 0).unwrap();
    let foe = new_object(&mut list, &mut ctx, trooper, enemy, 0).unwrap();
    let far = new_object(&mut list, &mut ctx, trooper, enemy, 0).unwrap();
    set_position(&mut list, &ctx, truck, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, friend, [205.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, foe, [195.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, far, [250.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let before = list.objects.len();
    set_boobytrapped(&mut list, &mut ctx, b"MineCharge", truck).unwrap();
    let bomb = before;
    assert_eq!(list.objects[bomb].producer, list.objects[truck].id);
    assert_ne!(list.objects[truck].status & booby_trapped, 0);
    // It rides on what can move.
    set_position(&mut list, &ctx, truck, [210.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    // Woken on this frame, it first runs on the next.
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let [x, y, z] = list.objects[truck].position;
    assert!(x > 205.0);
    assert_eq!(list.objects[bomb].position, [x, y, z + 5.0]);
    // A friend does not set it off; anyone else does, hurting by distance.
    let health = |list: &ObjectList, o: usize| {
        list.objects[o]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                iron_dunes_logic::module::ModuleState::ActiveBody(b) => Some(b.current_health),
                _ => None,
            })
            .unwrap()
    };
    let full = health(&list, far);
    assert!(!check_and_detonate(&mut list, &mut ctx, truck, Some(friend)).unwrap());
    assert_eq!(health(&list, foe), full);
    assert!(check_and_detonate(&mut list, &mut ctx, truck, Some(foe)).unwrap());
    assert_eq!(list.objects[truck].status & booby_trapped, 0);
    assert!(list.objects[bomb].effectively_dead);
    assert!(health(&list, foe) < full);
    assert_eq!(full - health(&list, foe), 7.0);
    assert_eq!(full - health(&list, far), 3.0);
    // Nothing is left to go off.
    assert!(!check_and_detonate(&mut list, &mut ctx, truck, Some(foe)).unwrap());
    // Another goes off as its victim dies.
    let before = list.objects.len();
    set_boobytrapped(&mut list, &mut ctx, b"MineCharge", truck).unwrap();
    let second = before;
    let other = new_object(&mut list, &mut ctx, truck_template, mine, 0).unwrap();
    set_position(&mut list, &ctx, other, [340.0, 340.0, 0.0]).unwrap();
    let stuck = list.objects.len();
    set_boobytrapped(&mut list, &mut ctx, b"StuckCharge", other).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let info = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, truck, &info).unwrap();
    assert!(list.objects[second].effectively_dead);
    // A charge that is no trap just goes with what it was on.
    attempt_damage(&mut list, &mut ctx, other, &info).unwrap();
    assert!(!list.objects[stuck].effectively_dead);
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    assert_ne!(
        list.objects[stuck].status & iron_dunes_logic::object::OBJECT_STATUS_DESTROYED,
        0
    );
}

#[test]
fn a_helix_arms_its_riders_for_garrison_and_lets_them_go_when_it_dies() {
    use iron_dunes_logic::ai::moving::ai_enter;
    use iron_dunes_logic::body::{attempt_damage, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{CommandSource, ModuleState};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let trooper = data.things.find_index(b"Trooper").unwrap();
    let copter = data.things.find_index(b"Copter").unwrap();
    let helix = new_object(&mut list, &mut ctx, copter, mine, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, trooper, mine, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, helix, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [150.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_enter(
        &mut list,
        &mut ctx,
        unit,
        module,
        helix,
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..600 {
        pathfind::process_pathfind_queue(&mut list, &mut ctx, 0).unwrap();
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        if list.objects[unit].contained_by.is_some() {
            break;
        }
    }
    const GARRISONED: u32 = 1;
    const HELD: u32 = 1 << 3;
    assert_eq!(list.objects[unit].contained_by, Some(helix));
    assert_ne!(list.objects[unit].disabled_mask & HELD, 0);
    assert_ne!(list.objects[unit].weapon_bonus_condition & GARRISONED, 0);
    let info = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, helix, &info).unwrap();
    assert_eq!(list.objects[unit].contained_by, None);
    assert_eq!(list.objects[unit].disabled_mask & HELD, 0);
    assert_eq!(list.objects[unit].weapon_bonus_condition & GARRISONED, 0);
    // A destroyed helix takes those inside with it.
    let helix = new_object(&mut list, &mut ctx, copter, mine, 0).unwrap();
    set_position(&mut list, &ctx, helix, [300.0, 300.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    iron_dunes_logic::destroy::destroy_object(&mut list, &mut ctx, helix).unwrap();
    assert_ne!(
        list.objects[helix].status & iron_dunes_logic::object::OBJECT_STATUS_DESTROYED,
        0
    );
}

#[test]
fn a_garrison_that_does_not_enclose_keeps_riders_at_its_stations() {
    use iron_dunes_logic::ai::moving::ai_enter;
    use iron_dunes_logic::body::{attempt_damage, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{CommandSource, ModuleState};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, _theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let trooper = data.things.find_index(b"Trooper").unwrap();
    let lookout = data.things.find_index(b"Lookout").unwrap();
    let building = new_object(&mut list, &mut ctx, lookout, mine, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, trooper, mine, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, building, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [120.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_enter(
        &mut list,
        &mut ctx,
        unit,
        module,
        building,
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..600 {
        pathfind::process_pathfind_queue(&mut list, &mut ctx, 0).unwrap();
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        if list.objects[unit].contained_by.is_some() {
            break;
        }
    }
    assert_eq!(list.objects[unit].contained_by, Some(building));
    // It stays where it stood, in sight, until it has a station.
    assert_ne!(list.objects[unit].position, [200.0, 200.0, 0.0]);
    update_objects(&mut list, &mut ctx).unwrap();
    let garrison = list.objects[building]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Garrison(_)))
        .unwrap();
    let ModuleState::Garrison(state) = &mut list.objects[building].modules[garrison].state else {
        unreachable!();
    };
    assert!(state.stations_loaded);
    // The test has no art, so it gives the building a station once its
    // garrisoned model has been seen: `monitorConditionChanges` redeploys
    // the riders, reloading the stations, whenever the model changes.
    let garrisoned = state.condition_state;
    assert_ne!(garrisoned, 0);
    state.stations = vec![([230.0, 200.0, 30.0], 0)];
    for _ in 0..3 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert_eq!(list.objects[unit].position, [230.0, 200.0, 30.0]);
    // Any other model seen next reloads them from the art: none.
    let ModuleState::Garrison(state) = &mut list.objects[building].modules[garrison].state else {
        unreachable!();
    };
    state.condition_state = 0;
    update_objects(&mut list, &mut ctx).unwrap();
    let ModuleState::Garrison(state) = &list.objects[building].modules[garrison].state else {
        unreachable!();
    };
    assert!(state.stations.is_empty());
    assert_eq!(state.condition_state, garrisoned);
    // Dead, it leaves, down on the ground.
    let info = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, unit, &info).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(list.objects[unit].contained_by, None);
    assert_eq!(list.objects[unit].position[2], 0.0);
}

#[test]
fn a_unit_enters_a_garrison_and_the_building_joins_its_player() {
    use iron_dunes_logic::ai::moving::ai_enter;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let trooper = data.things.find_index(b"Trooper").unwrap();
    let house = data.things.find_index(b"CivilianHouse").unwrap();
    let building = new_object(&mut list, &mut ctx, house, theirs, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, trooper, mine, 0).unwrap();
    let other = new_object(&mut list, &mut ctx, trooper, mine, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, building, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, other, [100.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let ai_of = |list: &ObjectList, object: usize| {
        list.objects[object]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
            .unwrap()
    };
    let module = ai_of(&list, unit);
    ai_enter(
        &mut list,
        &mut ctx,
        unit,
        module,
        building,
        CommandSource::Script,
    )
    .unwrap();
    assert!(matches!(
        last_ai(&list.objects[unit]).machine.as_ref().unwrap().state,
        AiStateId::Enter(_)
    ));
    let original_team = list.objects[building].team;
    for _ in 0..600 {
        update_objects(&mut list, &mut ctx).unwrap();
        if list.objects[unit].contained_by.is_some() {
            break;
        }
    }
    // Inside it is held at the center, and the building joins its player.
    assert_eq!(list.objects[unit].contained_by, Some(building));
    assert_eq!(list.objects[unit].position[0], 200.0);
    assert_ne!(list.objects[unit].disabled_mask & (1 << 3), 0);
    assert_eq!(list.objects[building].team, mine.unwrap());
    update_objects(&mut list, &mut ctx).unwrap();
    assert!(matches!(
        last_ai(&list.objects[unit]).machine.as_ref().unwrap().state,
        AiStateId::Idle
    ));
    // With no room, another does not even set out.
    let module = ai_of(&list, other);
    ai_enter(
        &mut list,
        &mut ctx,
        other,
        module,
        building,
        CommandSource::Script,
    )
    .unwrap();
    assert!(matches!(
        last_ai(&list.objects[other])
            .machine
            .as_ref()
            .unwrap()
            .state,
        AiStateId::Idle
    ));
    // The last rider gone, the building goes back to its team.
    iron_dunes_logic::destroy::destroy_object(&mut list, &mut ctx, unit).unwrap();
    assert_eq!(list.objects[building].team, original_team);
}

#[test]
fn a_unit_moves_out_of_the_way_of_an_allys_path() {
    use iron_dunes_logic::ai::moving::{ai_move_away_from_unit, ai_move_to_position};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiState, CommandSource, ModuleState};
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let walker = data.things.find_index(b"Walker").unwrap();
    let mover = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    let ally = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    list.objects[mover].position = [55.0, 205.0, 0.0];
    list.objects[ally].position = [205.0, 205.0, 0.0];
    let module = pathfind::ai_module(&list, mover).unwrap();
    let ai_of = |list: &ObjectList, at: usize| -> AiState {
        match &list.objects[at].modules[module].state {
            ModuleState::Ai(ai) => ai.as_ref().clone(),
            _ => unreachable!(),
        }
    };

    // The mover's path runs along a row of cells, past the ally.
    ai_move_to_position(
        &mut list,
        &mut ctx,
        mover,
        module,
        [355.0, 205.0, 0.0],
        CommandSource::Ai,
    )
    .unwrap();
    for _ in 0..2 {
        let err = update_objects(&mut list, &mut ctx);
        assert!(err.is_ok(), "{err:?}");
    }
    assert!(ai_of(&list, mover).path.is_some());
    let mover_id = list.objects[mover].id;

    // Without a path, the unit only notes who it moved from.
    let ally_id = list.objects[ally].id;
    ai_move_away_from_unit(&mut list, &mut ctx, mover, module, ally).unwrap();
    let state = ai_of(&list, mover);
    assert_eq!(state.move_out_of_way[0], ally_id);
    assert!(state.machine.unwrap().temporary.is_none());

    // The ally finds a way clear of the path, in the temporary state, for
    // at most ten seconds; the current state stays idle, so it is not
    // moving, as the original's isMoving has it.
    ai_move_away_from_unit(&mut list, &mut ctx, ally, module, mover).unwrap();
    let state = ai_of(&list, ally);
    let machine = state.machine.as_ref().unwrap();
    let temporary = machine.temporary.as_ref().expect("a temporary state");
    assert_eq!(temporary.frame_end, ctx.frame + 300);
    assert!(temporary.move_to.waiting_for_path);
    assert_eq!(state.move_out_of_way[0], mover_id);
    assert!(state.is_idle() && !state.is_moving());
    assert!(!state.waiting_for_path);
    let path = state.path.as_ref().expect("a path");
    let end = path.nodes[path.last().unwrap()].position;
    assert!((end[1] - 205.0).abs() >= 5.0, "still in the way at {end:?}");

    // Told again by the same unit, it goes on as it was.
    let before = state.path.clone();
    ai_move_away_from_unit(&mut list, &mut ctx, ally, module, mover).unwrap();
    assert_eq!(ai_of(&list, ally).path, before);

    // A walker without physics never gets there, so the state runs out of
    // time on the frame after its last: the path goes, and the units it
    // moved from are forgotten.
    let frame_end = temporary.frame_end;
    while ai_of(&list, ally).machine.unwrap().temporary.is_some() {
        let err = update_objects(&mut list, &mut ctx);
        assert!(err.is_ok(), "{err:?}");
        assert!(ctx.frame <= frame_end + 2, "still moving out of the way");
    }
    assert_eq!(ctx.frame, frame_end + 2);
    let state = ai_of(&list, ally);
    assert!(state.path.is_none());
    assert_eq!(state.move_out_of_way, [0, 0]);
    assert!(!state.can_path_through_units);
    assert!(state.movement_complete || !state.is_moving);
}

#[test]
fn a_path_climbs_onto_a_bridge_and_leaves_it_by_its_ends() {
    use iron_dunes_logic::ai::moving::ai_move_to_position;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiState, CommandSource, ModuleState};
    use iron_dunes_logic::object::{set_position, LAYER_GROUND};
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::{Bridge, BridgeInfo, Terrain};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    // A low, level deck, which blocks the ground under it, along y = 205.
    let bridge = Bridge::new(
        b"Deck".to_vec(),
        BridgeInfo {
            from: [200.0, 205.0, 1.0],
            to: [400.0, 205.0, 1.0],
            bridge_width: 40.0,
            from_left: [200.0, 225.0, 1.0],
            from_right: [200.0, 185.0, 1.0],
            to_left: [400.0, 225.0, 1.0],
            to_right: [400.0, 185.0, 1.0],
        },
    );
    list.bridges.push(bridge);
    let deck = list.pathfinder.add_bridge(0);
    list.bridges[0].layer = deck;
    assert_ne!(deck, LAYER_GROUND);
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    assert_eq!(list.pathfinder.zones.unknown, None);
    let walker = data.things.find_index(b"Walker").unwrap();
    let mover = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    set_position(&mut list, &ctx, mover, [125.0, 205.0, 0.0]).unwrap();
    let module = pathfind::ai_module(&list, mover).unwrap();
    let ai = |list: &ObjectList, at: usize| -> AiState {
        match &list.objects[at].modules[module].state {
            ModuleState::Ai(ai) => ai.as_ref().clone(),
            _ => unreachable!(),
        }
    };
    let layers = |state: &AiState| -> Vec<u8> {
        let path = state.path.as_ref().expect("a path");
        let mut layers = Vec::new();
        let mut node = path.first();
        while let Some(n) = node {
            layers.push(path.nodes[n].layer);
            node = path.nodes[n].next;
        }
        layers
    };

    // Up onto the deck from the ground: it starts on the ground and ends
    // on the deck, at the deck's height.
    ai_move_to_position(
        &mut list,
        &mut ctx,
        mover,
        module,
        [305.0, 205.0, 1.0],
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..2 {
        let err = update_objects(&mut list, &mut ctx);
        assert!(err.is_ok(), "{err:?}");
    }
    let state = ai(&list, mover);
    let on_path = layers(&state);
    assert_eq!(on_path.first(), Some(&LAYER_GROUND));
    assert_eq!(on_path.last(), Some(&deck));
    let path = state.path.as_ref().unwrap();
    assert_eq!(path.nodes[path.last().unwrap()].position[2], 1.0);

    // Off the deck past its far end: it starts on the deck, and ends on
    // the ground. The hierarchical search starts from the bridge's ends.
    let leaver = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    set_position(&mut list, &ctx, leaver, [315.0, 205.0, 1.0]).unwrap();
    iron_dunes_logic::object::set_layer(&mut list, &ctx, leaver, deck).unwrap();
    ai_move_to_position(
        &mut list,
        &mut ctx,
        leaver,
        module,
        [505.0, 205.0, 0.0],
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..2 {
        let err = update_objects(&mut list, &mut ctx);
        assert!(err.is_ok(), "{err:?}");
    }
    let state = ai(&list, leaver);
    let on_path = layers(&state);
    assert_eq!(on_path.first(), Some(&deck));
    assert_eq!(on_path.last(), Some(&LAYER_GROUND));
    let path = state.path.as_ref().unwrap();
    assert_eq!(path.nodes[path.last().unwrap()].position[2], 0.0);
}

/// A gatherer forced to want supplies runs back and forth from a warehouse
/// to a center until the warehouse is empty, and then has nothing to do.
fn gather_a_warehouse_dry(template: &[u8]) -> (u32, AiState) {
    gather_a_warehouse_dry_as(template, iron_dunes_logic::player::PlayerType::Computer)
}

fn gather_a_warehouse_dry_as(
    template: &[u8],
    player_type: iron_dunes_logic::player::PlayerType,
) -> (u32, AiState) {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::SupplyTruckState;
    use iron_dunes_logic::object::{set_position, INVALID_ID};
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::upgrade::on_build_complete;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    players.players[1].player_type = player_type;
    let start_money = players.players[1].money;
    let team = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let mut make = |list: &mut ObjectList, name: &[u8], at: [f32; 3]| {
        let thing = data.things.find_index(name).unwrap();
        let made = new_object(list, &mut ctx, thing, team, 0).unwrap();
        set_position(list, &ctx, made, at).unwrap();
        made
    };
    let stash = make(&mut list, b"Stash", [150.0, 200.0, 0.0]);
    let depot = make(&mut list, b"Depot", [300.0, 200.0, 0.0]);
    let gatherer = make(&mut list, template, [220.0, 150.0, 0.0]);
    on_build_complete(&mut list, depot, &mut ctx).unwrap();
    let module = pathfind::ai_module(&list, gatherer).unwrap();
    let ModuleState::Ai(ai) = &mut list.objects[gatherer].modules[module].state else {
        unreachable!();
    };
    ai.force_wanting = true;
    let state = |list: &ObjectList| -> AiState {
        match &list.objects[gatherer].modules[module].state {
            ModuleState::Ai(ai) => ai.as_ref().clone(),
            _ => unreachable!(),
        }
    };
    let mut most_boxes = 0;
    let mut paid = false;
    for _ in 0..3000 {
        let result = update_objects(&mut list, &mut ctx);
        assert!(result.is_ok(), "{result:?}");
        most_boxes = most_boxes.max(state(&list).number_boxes);
        let money = ctx.players.players[1].money;
        // Paid for two boxes on the way, before the last box is fetched.
        paid = paid || money == start_money + 200;
        let now = state(&list);
        if money == start_money + 300
            && now.is_idle()
            && now.supply_truck == Some(SupplyTruckState::Idle)
        {
            break;
        }
    }
    if player_type == iron_dunes_logic::player::PlayerType::Human {
        assert_eq!(most_boxes, 0);
        return (ctx.players.players[1].money - start_money, state(&list));
    }
    assert_eq!(most_boxes, 2);
    assert!(paid);
    for at in [stash, depot] {
        let module = (0..list.objects[at].modules.len())
            .find(|&m| matches!(list.objects[at].modules[m].state, ModuleState::Dock(_)))
            .unwrap();
        let ModuleState::Dock(dock) = &list.objects[at].modules[module].state else {
            unreachable!();
        };
        assert_eq!(dock.active_docker, INVALID_ID);
        assert!(dock
            .approach_position_owners
            .iter()
            .all(|&o| o == INVALID_ID));
        if dock.is_warehouse {
            assert_eq!(dock.boxes_stored, 0);
        }
    }
    (ctx.players.players[1].money - start_money, state(&list))
}

#[test]
fn a_supply_truck_gathers_a_warehouse_dry_and_goes_idle() {
    use iron_dunes_logic::module::SupplyTruckState;
    let (paid, state) = gather_a_warehouse_dry(b"Hauler");
    assert_eq!(paid, 300);
    assert_eq!(state.number_boxes, 0);
    assert!(!state.force_wanting);
    assert_eq!(state.supply_truck, Some(SupplyTruckState::Idle));
}

#[test]
fn an_empty_chinook_gathers_a_warehouse_dry() {
    let (paid, state) = gather_a_warehouse_dry(b"Ferry");
    assert_eq!(paid, 300);
    assert_eq!(state.number_boxes, 0);
}

#[test]
fn a_human_players_truck_does_not_seek_a_shrouded_warehouse() {
    // Nothing here looks, so all of it is shrouded for the player.
    let (paid, state) =
        gather_a_warehouse_dry_as(b"Hauler", iron_dunes_logic::player::PlayerType::Human);
    assert_eq!(paid, 0);
    assert_eq!(state.number_boxes, 0);
}

#[test]
fn a_worker_gathers_a_warehouse_dry_and_acts_as_a_dozer_again() {
    let (paid, state) = gather_a_warehouse_dry(b"Laborer");
    assert_eq!(paid, 300);
    assert_eq!(state.number_boxes, 0);
    assert!(!state.worker_as_supply_truck);
}

/// Stands `unit` of the player, with the given type, near an enemy `other`
/// `distance` away, and runs 50 frames: the unit's next mood check and how
/// the frames went.
fn look_for_a_mood_target(
    unit: &[u8],
    player_type: iron_dunes_logic::player::PlayerType,
    other: &[u8],
    distance: f32,
) -> (u32, bool, std::io::Result<()>) {
    let (next, offset, result, _) = run_a_mood_search(unit, player_type, other, distance, true);
    (next, offset, result)
}

/// Runs 50 frames, or until an attack starts if `stop_at_attack` (an error
/// saying so), and gives the enemy's health and whether it died too.
fn run_a_mood_search(
    unit: &[u8],
    player_type: iron_dunes_logic::player::PlayerType,
    other: &[u8],
    distance: f32,
    stop_at_attack: bool,
) -> (u32, bool, std::io::Result<()>, (f32, bool)) {
    run_a_mood_search_for(50, None, unit, player_type, other, distance, stop_at_attack)
}

#[allow(clippy::too_many_arguments)]
fn run_a_mood_search_for(
    frames: u32,
    attitude: Option<i32>,
    unit: &[u8],
    player_type: iron_dunes_logic::player::PlayerType,
    other: &[u8],
    distance: f32,
    stop_at_attack: bool,
) -> (u32, bool, std::io::Result<()>, (f32, bool)) {
    run_a_scored_mood_search(
        frames,
        attitude,
        unit,
        player_type,
        other,
        distance,
        stop_at_attack,
        false,
    )
    .0
}

/// [`run_a_mood_search_for`], the enemy perhaps of a playable side, with the
/// unit's experience and level and its player's skill points.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn run_a_scored_mood_search(
    frames: u32,
    attitude: Option<i32>,
    unit: &[u8],
    player_type: iron_dunes_logic::player::PlayerType,
    other: &[u8],
    distance: f32,
    stop_at_attack: bool,
    playable_enemy: bool,
) -> (
    (u32, bool, std::io::Result<()>, (f32, bool)),
    (i32, usize, i32),
) {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, ModuleState};
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    players.players[1].player_type = player_type;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    if playable_enemy {
        players.players[0].template = players.players[1].template;
    }
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let template = data.things.find_index(unit).unwrap();
    let picket = new_object(&mut list, &mut ctx, template, mine, 0).unwrap();
    if other == b"FlaredTarget" {
        let boost = ctx.upgrades.find(b"Upgrade_Boost", ctx.name_keys).unwrap();
        ctx.players.players[0].upgrades_completed |=
            iron_dunes_logic::upgrade::template_mask(boost);
    }
    let template = data.things.find_index(other).unwrap();
    let enemy = new_object(&mut list, &mut ctx, template, theirs, 0).unwrap();
    let at = [100.0 + distance, 100.0, 0.0];
    iron_dunes_logic::object::set_position(&mut list, &ctx, picket, [100.0, 100.0, 0.0]).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, enemy, at).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let module = pathfind::ai_module(&list, picket).unwrap();
    if let Some(attitude) = attitude {
        let ModuleState::Ai(state) = &mut list.objects[picket].modules[module].state else {
            unreachable!();
        };
        state.attitude = attitude;
    }
    let mut result = Ok(());
    for _ in 0..frames {
        result = update_objects(&mut list, &mut ctx);
        if result.is_err() {
            break;
        }
        let ModuleState::Ai(state) = &list.objects[picket].modules[module].state else {
            unreachable!();
        };
        let machine = state.machine.as_ref().unwrap();
        if stop_at_attack && matches!(machine.state, AiStateId::Attack(_)) {
            result = Err(std::io::Error::other("attacking a mood target"));
            break;
        }
    }
    let ModuleState::Ai(state) = &list.objects[picket].modules[module].state else {
        unreachable!();
    };
    let enemy = &list.objects[enemy];
    (
        (
            state.next_mood_check_time,
            state.randomly_offset_mood_check,
            result,
            (
                iron_dunes_logic::body::health(enemy),
                enemy.effectively_dead,
            ),
        ),
        (
            list.objects[picket].experience,
            list.objects[picket].veterancy_level,
            ctx.players.players[1].skill_points,
        ),
    )
}

#[test]
fn a_networked_shot_asks_its_kind_for_a_locked_burst() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::weapon::WeaponLock;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let spotter = data.things.find_index(b"Spotter").unwrap();
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let shooter = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    // Too far to see the enemy itself, but within the request's range.
    let helper = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, helper, [100.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [140.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let mut assisted = None;
    for _ in 0..50 {
        update_objects(&mut list, &mut ctx).unwrap();
        let set = &list.objects[helper].weapon_set;
        if set.lock == WeaponLock::Temporarily {
            assisted = assisted.or(set.weapons[set.current]
                .as_ref()
                .map(|weapon| weapon.max_shot_count));
        }
    }
    assert!(matches!(assisted, Some(1..=3)), "{assisted:?}");
    assert_eq!(list.objects[shooter].weapon_set.lock, WeaponLock::NotLocked);
}

#[test]
fn units_wander_panic_and_follow_exact_paths_and_teams_keep_together() {
    use iron_dunes_logic::ai::moving::ai_follow_waypoint_path_as_team;
    use iron_dunes_logic::ai::wander::{
        ai_follow_waypoint_path_exact, ai_wander, ai_wander_in_place,
    };
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::object::set_position;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    use iron_dunes_map::terrain_logic::Waypoint;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let waypoint = |id: u32, x: f32, links: Vec<usize>| Waypoint {
        id,
        name: Vec::new(),
        location: [x, 200.0, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links,
    };
    let waypoints = [waypoint(1, 200.0, vec![1]), waypoint(2, 300.0, Vec::new())];
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let team = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let thing = data.things.find_index(b"Hauler").unwrap();
    let group = ctx.players.players[0].default_team;
    let new_unit =
        |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: Option<usize>, y: f32| {
            let unit = new_object(list, ctx, thing, team, 0).unwrap();
            set_position(list, ctx, unit, [100.0, y, 0.0]).unwrap();
            unit
        };
    let (roamer, panicker, exact, near, far) = (
        new_unit(&mut list, &mut ctx, team, 200.0),
        new_unit(&mut list, &mut ctx, team, 150.0),
        new_unit(&mut list, &mut ctx, team, 250.0),
        new_unit(&mut list, &mut ctx, group, 180.0),
        new_unit(&mut list, &mut ctx, group, 220.0),
    );
    let settled = new_unit(&mut list, &mut ctx, team, 120.0);
    update_objects(&mut list, &mut ctx).unwrap();
    let ai_of = |list: &ObjectList, unit| pathfind::ai_module(list, unit).unwrap();
    let m = ai_of(&list, roamer);
    ai_wander_in_place(&mut list, &mut ctx, roamer, m, CommandSource::Ai).unwrap();
    let m = ai_of(&list, panicker);
    ai_wander(&mut list, &mut ctx, panicker, m, 0, true, CommandSource::Ai).unwrap();
    let m = ai_of(&list, exact);
    ai_follow_waypoint_path_exact(&mut list, &mut ctx, exact, m, 0, false, CommandSource::Ai)
        .unwrap();
    let m = ai_of(&list, settled);
    ai_wander(&mut list, &mut ctx, settled, m, 1, false, CommandSource::Ai).unwrap();
    let origin = list.objects[roamer].position;
    let mut roamed: f32 = 0.0;
    let state_of =
        |list: &ObjectList, unit| last_ai(&list.objects[unit]).machine.clone().unwrap().state;
    assert!(matches!(state_of(&list, panicker), AiStateId::Wander(w) if w.panic));
    for _ in 0..1500 {
        update_objects(&mut list, &mut ctx).unwrap();
        let at = list.objects[roamer].position;
        roamed = roamed.max((at[0] - origin[0]).hypot(at[1] - origin[1]));
    }
    // Wandering in place never ends and goes somewhere near where it began.
    assert!(matches!(
        state_of(&list, roamer),
        AiStateId::WanderInPlace(_)
    ));
    assert!(roamed > 1.0, "{roamed}");
    assert!(roamed < 100.0, "{roamed}");
    // The others went along their paths, and ended idle at the last waypoint.
    for unit in [panicker, exact, settled] {
        let state = last_ai(&list.objects[unit]);
        assert!(state.is_idle(), "{:?}", state_of(&list, unit));
        assert!(list.objects[unit].position[0] > 250.0);
    }
    assert_eq!(last_ai(&list.objects[exact]).completed_waypoint, Some(0));
    assert_eq!(last_ai(&list.objects[panicker]).completed_waypoint, Some(1));
    // A team keeps its members' offsets from its center and goes on together.
    for unit in [near, far] {
        let m = ai_of(&list, unit);
        ai_follow_waypoint_path_as_team(&mut list, &mut ctx, unit, m, 0, CommandSource::Ai)
            .unwrap();
    }
    assert_eq!(ctx.teams.teams[group.unwrap()].current_waypoint, Some(0));
    for _ in 0..1500 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert!(last_ai(&list.objects[near]).is_idle());
    assert!(last_ai(&list.objects[far]).is_idle());
    let (a, b) = (list.objects[near].position, list.objects[far].position);
    assert!(a[0] > 250.0 && b[0] > 250.0, "{a:?} {b:?}");
    assert!(b[1] - a[1] > 20.0, "{a:?} {b:?}");
}

/// `StateMachine::clear` of a wander-in-place or an exact waypoint path runs
/// only the state's `onExit` and never enters AI_IDLE, so a new command draws
/// no idle sleep offset (`reference/ea-StateMachine.cpp:351-370`,
/// `ea-AIStates.cpp:2336-2344, 4738-4741`). And a new locomotor set has the
/// object's group recompute its speed (`ea-AIUpdate.cpp:857-891`).
#[test]
fn clearing_a_wander_draws_no_idle_offset_and_a_new_locomotor_set_dirties_the_group() {
    use iron_dunes_logic::ai::moving::ai_move_to_position;
    use iron_dunes_logic::ai::wander::{ai_follow_waypoint_path_exact, ai_wander_in_place};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::object::set_position;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    use iron_dunes_map::terrain_logic::Waypoint;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let waypoint = |id: u32, x: f32, links: Vec<usize>| Waypoint {
        id,
        name: Vec::new(),
        location: [x, 200.0, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links,
    };
    let waypoints = [waypoint(1, 200.0, vec![1]), waypoint(2, 300.0, Vec::new())];
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let team = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let thing = data.things.find_index(b"Bystander").unwrap();
    let unit = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, y: f32| {
        let unit = new_object(list, ctx, thing, team, 0).unwrap();
        set_position(list, ctx, unit, [100.0, y, 0.0]).unwrap();
        unit
    };
    let (idler, roamer, exact) = (
        unit(&mut list, &mut ctx, 150.0),
        unit(&mut list, &mut ctx, 200.0),
        unit(&mut list, &mut ctx, 250.0),
    );
    update_objects(&mut list, &mut ctx).unwrap();
    let ai_of = |list: &ObjectList, unit| pathfind::ai_module(list, unit).unwrap();

    // The roamer's group is clean before it changes locomotor sets.
    let group = list.ai_groups.create_group();
    assert!(list.ai_groups.add_member(group, list.objects[roamer].id));
    let mut groups = std::mem::take(&mut list.ai_groups);
    groups.get_speed(&list, &ctx, group).unwrap();
    list.ai_groups = groups;
    assert!(!list.ai_groups.group(group).unwrap().dirty());
    let m = ai_of(&list, roamer);
    ai_wander_in_place(&mut list, &mut ctx, roamer, m, CommandSource::Ai).unwrap();
    assert!(list.ai_groups.group(group).unwrap().dirty());

    let m = ai_of(&list, exact);
    ai_follow_waypoint_path_exact(&mut list, &mut ctx, exact, m, 0, false, CommandSource::Ai)
        .unwrap();
    for _ in 0..5 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    // A player's move draws the same from a wander or an exact path as
    // from idle: no idle sleep offset.
    let draws = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, unit| {
        let before = ctx.random.state();
        let m = pathfind::ai_module(list, unit).unwrap();
        ai_move_to_position(
            list,
            ctx,
            unit,
            m,
            [300.0, 300.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        let after = ctx.random.state();
        let mut probe = Random::from_state(before);
        let mut n = 0;
        while probe.state() != after {
            probe.next_u32();
            n += 1;
            assert!(n < 1000);
        }
        n
    };
    let from_idle = draws(&mut list, &mut ctx, idler);
    assert_eq!(draws(&mut list, &mut ctx, roamer), from_idle);
    assert_eq!(draws(&mut list, &mut ctx, exact), from_idle);
}

/// `AIFollowWaypointPathExactState::onEnter` gives the waypoint to the
/// machine's goal, never to its own `AIInternalMoveToState::m_goalPosition`,
/// which keeps the constructor's zero (`ea-AIStateMachine.h:253`,
/// `ea-AIStates.cpp:4287-4330`). A follower whose path `destroyObject` took
/// away repaths to that zero (`ea-AIStates.cpp:1607`), not to the waypoint
/// (MD_CHI05's deleted CINE_Invaders01 at 1234).
#[test]
fn an_exact_path_follower_repaths_to_its_states_zero_goal() {
    use iron_dunes_logic::ai::wander::ai_follow_waypoint_path_exact;
    use iron_dunes_logic::destroy::destroy_object;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::object::set_position;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    use iron_dunes_map::terrain_logic::Waypoint;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let waypoint = |id: u32, x: f32, links: Vec<usize>| Waypoint {
        id,
        name: Vec::new(),
        location: [x, 200.0, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links,
    };
    let waypoints = [waypoint(1, 300.0, vec![1]), waypoint(2, 400.0, Vec::new())];
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let team = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let thing = data.things.find_index(b"Bystander").unwrap();
    let exact = new_object(&mut list, &mut ctx, thing, team, 0).unwrap();
    set_position(&mut list, &ctx, exact, [100.0, 200.0, 0.0]).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let m = pathfind::ai_module(&list, exact).unwrap();
    ai_follow_waypoint_path_exact(&mut list, &mut ctx, exact, m, 0, false, CommandSource::Ai)
        .unwrap();
    let machine = last_ai(&list.objects[exact]).machine.clone().unwrap();
    assert_eq!(machine.goal_position, [300.0, 200.0, 0.0]);
    let AiStateId::FollowWaypointExact(state) = machine.state else {
        panic!("not following the exact path: {:?}", machine.state);
    };
    assert_eq!(state.move_to.goal_position, [0.0; 3]);
    for _ in 0..3 {
        ctx.frame += 1;
        update_objects(&mut list, &mut ctx).unwrap();
    }
    // Deleted at the start of a frame, it still updates before the frame's
    // end takes it out of the world.
    ctx.frame += 1;
    destroy_object(&mut list, &mut ctx, exact).unwrap();
    iron_dunes_logic::frame::update_sleepy_modules(&mut list, &mut ctx).unwrap();
    let ai = last_ai(&list.objects[exact]);
    assert!(ai.waiting_for_path);
    assert_eq!(ai.requested_destination, [0.0; 3]);
    assert!(!ai.is_final_goal);
}

#[test]
fn a_reinforcement_team_arrives_on_foot_or_is_carried_and_let_out() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::reinforce::do_create_reinforcements;
    use iron_dunes_logic::team::CreateUnitsInfo;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    use iron_dunes_map::terrain_logic::Waypoint;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    // Across the rows the members stand in, and each team from its own place,
    // or the trucks' paths would send those standing in their way aside.
    let waypoint = |id: u32, name: &[u8], x: f32, y: f32| Waypoint {
        id,
        name: name.to_vec(),
        location: [x, y, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links: Vec::new(),
    };
    let waypoints = [
        waypoint(1, b"Start", 200.0, 100.0),
        waypoint(2, b"Rally", 200.0, 300.0),
        waypoint(3, b"Dock", 400.0, 100.0),
    ];
    let on_foot = players.players[0].default_team.unwrap();
    let carried = players.players[1].default_team.unwrap();
    let (on_foot_name, carried_name) = (
        teams.prototypes[teams.teams[on_foot].prototype]
            .name
            .clone(),
        teams.prototypes[teams.teams[carried].prototype]
            .name
            .clone(),
    );
    let troopers = vec![CreateUnitsInfo {
        min_units: 3,
        max_units: 3,
        unit_thing_name: b"Trooper".to_vec(),
    }];
    for (team, transport, start) in [
        (on_foot, &b""[..], &b"Start"[..]),
        (carried, &b"TroopTruck"[..], &b"Dock"[..]),
    ] {
        let proto = teams.teams[team].prototype;
        let info = &mut teams.prototypes[proto].template;
        info.units_info = troopers.clone();
        info.transport_unit_type = transport.to_vec();
        info.start_reinforce_waypoint = start.to_vec();
        info.transports_exit = true;
        teams.teams[team].active = false;
    }
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    update_objects(&mut list, &mut ctx).unwrap();
    // No such waypoint or team does nothing.
    do_create_reinforcements(&mut list, &mut ctx, b"Nobody", b"Rally").unwrap();
    do_create_reinforcements(&mut list, &mut ctx, &on_foot_name, b"Nowhere").unwrap();
    assert!(ctx.teams.teams[on_foot].members.is_empty());
    // On foot, the team is active at once and walks from the origin.
    do_create_reinforcements(&mut list, &mut ctx, &on_foot_name, b"Rally").unwrap();
    assert!(ctx.teams.teams[on_foot].active);
    let walkers = ctx.teams.teams[on_foot].members.clone();
    assert_eq!(walkers.len(), 3);
    assert!(walkers.iter().all(|&w| list.objects[w].position[1] < 150.0));
    // Carried, two trucks are needed for three troopers, the second made at
    // the destination, and the team is not active until they let them out.
    do_create_reinforcements(&mut list, &mut ctx, &carried_name, b"Rally").unwrap();
    assert!(!ctx.teams.teams[carried].active);
    let members = ctx.teams.teams[carried].members.clone();
    let truck = ctx.things.find_index(b"TroopTruck").unwrap();
    let is_truck = |list: &ObjectList, m: usize| list.objects[m].template == truck;
    let trucks: Vec<usize> = members
        .iter()
        .copied()
        .filter(|&m| is_truck(&list, m))
        .collect();
    let riders: Vec<usize> = members
        .iter()
        .copied()
        .filter(|&m| !is_truck(&list, m))
        .collect();
    assert_eq!((trucks.len(), riders.len()), (2, 3));
    assert!(riders
        .iter()
        .all(|&r| list.objects[r].contained_by.is_some()));
    let mut activated = false;
    for _ in 0..1500 {
        update_objects(&mut list, &mut ctx).unwrap();
        activated |= ctx.teams.teams[carried].active;
    }
    assert!(activated);
    for walker in walkers {
        assert!(list.objects[walker].position[1] > 250.0);
    }
    // Their riders are out at the rally, and the trucks left and were deleted.
    for rider in riders {
        let o = &list.objects[rider];
        assert!(o.contained_by.is_none(), "{:?}", o.position);
        assert!(o.position[1] > 200.0, "{:?}", o.position);
    }
    let left = ctx.teams.teams[carried]
        .members
        .iter()
        .filter(|&&m| is_truck(&list, m))
        .count();
    assert_eq!(left, 0);
}

#[test]
fn a_computer_players_alert_unit_attacks_along_its_waypoint_path() {
    use iron_dunes_logic::ai::moving::ai_follow_waypoint_path;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
    use iron_dunes_logic::object::set_position;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    use iron_dunes_map::terrain_logic::Waypoint;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1].player_type = iron_dunes_logic::player::PlayerType::Computer;
    players.players[1]
        .relations
        .insert(0, iron_dunes_logic::player::Relationship::Enemies);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.alert_range_modifier = 1.0;
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let waypoint = |id: u32, x: f32, links: Vec<usize>| Waypoint {
        id,
        name: Vec::new(),
        location: [x, 200.0, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links,
    };
    let waypoints = [waypoint(1, 200.0, vec![1]), waypoint(2, 300.0, Vec::new())];
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (team, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let thing = data.things.find_index(b"Chaser").unwrap();
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let unit = new_object(&mut list, &mut ctx, thing, team, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [150.0, 180.0, 0.0]).unwrap();
    iron_dunes_logic::partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = pathfind::ai_module(&list, unit).unwrap();
    let ModuleState::Ai(state) = &mut list.objects[unit].modules[module].state else {
        unreachable!();
    };
    state.attitude = 1;
    ai_follow_waypoint_path(&mut list, &mut ctx, unit, module, 0, CommandSource::Ai).unwrap();
    let follow_of =
        |list: &ObjectList| match last_ai(&list.objects[unit]).machine.clone().unwrap().state {
            AiStateId::FollowWaypointPath(follow) => Some(follow),
            _ => None,
        };
    assert!(!follow_of(&list).unwrap().attack_follow);
    // Its first update turns it to attacking along the path, and it attacks.
    let mut attacked = false;
    for _ in 0..200 {
        pathfind::process_pathfind_queue(&mut list, &mut ctx, 0).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        if let Some(follow) = follow_of(&list) {
            assert!(follow.attack_follow);
            attacked |= follow.attack.is_some();
        }
        if attacked {
            break;
        }
    }
    assert!(attacked);
    // With the enemy gone it goes on to the end of its path, then idles.
    iron_dunes_logic::destroy::destroy_object(&mut list, &mut ctx, enemy).unwrap();
    for _ in 0..3000 {
        pathfind::process_pathfind_queue(&mut list, &mut ctx, 0).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        if follow_of(&list).is_none() {
            break;
        }
    }
    assert!(follow_of(&list).is_none());
    let at = list.objects[unit].position;
    assert!((at[0] - 300.0).hypot(at[1] - 200.0) < 40.0, "{at:?}");
}

#[test]
fn a_unit_walks_its_waypoint_path_to_the_end_and_goes_idle() {
    use iron_dunes_logic::ai::moving::ai_follow_waypoint_path;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::object::set_position;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    use iron_dunes_map::terrain_logic::Waypoint;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let waypoint = |id: u32, x: f32, links: Vec<usize>| Waypoint {
        id,
        name: Vec::new(),
        location: [x, 200.0, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links,
    };
    let waypoints = [waypoint(1, 200.0, vec![1]), waypoint(2, 300.0, Vec::new())];
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let team = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let thing = data.things.find_index(b"Hauler").unwrap();
    let unit = new_object(&mut list, &mut ctx, thing, team, 0).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 200.0, 0.0]).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = pathfind::ai_module(&list, unit).unwrap();
    ai_follow_waypoint_path(&mut list, &mut ctx, unit, module, 0, CommandSource::Ai).unwrap();
    let mut furthest: f32 = 0.0;
    for _ in 0..3000 {
        update_objects(&mut list, &mut ctx).unwrap();
        furthest = furthest.max(list.objects[unit].position[0]);
        let ModuleState::Ai(state) = &list.objects[unit].modules[module].state else {
            unreachable!();
        };
        if state.is_idle() {
            break;
        }
    }
    let ModuleState::Ai(state) = &list.objects[unit].modules[module].state else {
        unreachable!();
    };
    assert!(state.is_idle());
    // It went through the first waypoint to the last.
    assert!(furthest > 250.0, "{furthest}");
    assert!((list.objects[unit].position[0] - 300.0).abs() < 20.0);
}

#[test]
fn a_scripted_assault_transport_forgets_its_members_and_walks_its_path() {
    use iron_dunes_logic::ai::moving::ai_follow_waypoint_path;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::object::set_position;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    use iron_dunes_map::terrain_logic::Waypoint;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let waypoint = |id: u32, x: f32, links: Vec<usize>| Waypoint {
        id,
        name: Vec::new(),
        location: [x, 200.0, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links,
    };
    let waypoints = [waypoint(1, 200.0, vec![1]), waypoint(2, 300.0, Vec::new())];
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let team = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let thing = data.things.find_index(b"AssaultRoller").unwrap();
    let unit = new_object(&mut list, &mut ctx, thing, team, 0).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 200.0, 0.0]).unwrap();
    for _ in 0..3 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    let module = pathfind::ai_module(&list, unit).unwrap();
    let members = |list: &ObjectList| {
        let ModuleState::Ai(state) = &list.objects[unit].modules[module].state else {
            unreachable!();
        };
        state.assault_transport.as_ref().unwrap().members.len()
    };
    assert_eq!(members(&list), 2);
    // A script's order resets it: its riders are no longer members, until
    // its next update takes them on again.
    ai_follow_waypoint_path(&mut list, &mut ctx, unit, module, 0, CommandSource::Script).unwrap();
    assert_eq!(members(&list), 0);
    let mut furthest: f32 = 0.0;
    for _ in 0..3000 {
        update_objects(&mut list, &mut ctx).unwrap();
        furthest = furthest.max(list.objects[unit].position[0]);
        let ModuleState::Ai(state) = &list.objects[unit].modules[module].state else {
            unreachable!();
        };
        if state.is_idle() {
            break;
        }
    }
    let ModuleState::Ai(state) = &list.objects[unit].modules[module].state else {
        unreachable!();
    };
    assert!(state.is_idle());
    // It went through the first waypoint to the last.
    assert!(furthest > 250.0, "{furthest}");
    assert!((list.objects[unit].position[0] - 300.0).abs() < 20.0);
}

#[test]
fn a_kill_of_a_playable_enemy_brings_experience_and_skill_points() {
    let (outcome, scored) = run_a_scored_mood_search(
        50,
        None,
        b"Rookie",
        iron_dunes_logic::player::PlayerType::Human,
        b"Rookie",
        40.0,
        false,
        true,
    );
    assert!(outcome.2.is_ok(), "{:?}", outcome.2);
    assert!(outcome.3 .1);
    // The victim's value at its level, the skill points being the same.
    // REAL_TO_INT_CEIL adds 0x3F7FFFFF and truncates (ea-BaseType.h:222-243), so each whole award n > 0 becomes n + 1.
    assert_eq!(scored, (5, 1, 6));
}

#[test]
fn a_unit_shoots_the_mood_target_it_finds_until_it_dies() {
    use iron_dunes_logic::player::PlayerType;
    // Ten shots of 10 kill it within the 50 frames; the unit is left idle.
    let (.., result, (health, dead)) =
        run_a_mood_search(b"Picket", PlayerType::Human, b"Picket", 40.0, false);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 0.0);
    assert!(dead);
    // Passive to one that cannot reach it: out of its weapon's range, an
    // enemy out of sight is not looked for.
    let (.., result, (health, dead)) =
        run_a_mood_search(b"Picket", PlayerType::Computer, b"Picket", 150.0, false);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 100.0);
    assert!(!dead);
}

#[test]
fn a_turret_turns_to_its_victim_before_it_fires() {
    use iron_dunes_logic::player::PlayerType;
    // Turning at once, it fires as the unit without one does.
    let (.., result, (health, dead)) =
        run_a_mood_search(b"QuickGunTower", PlayerType::Human, b"Picket", 40.0, false);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 0.0);
    assert!(dead);
    // A quarter turn away at a degree a second, no shot in 50 frames.
    let (.., result, (health, dead)) =
        run_a_mood_search(b"SlowGunTower", PlayerType::Human, b"Picket", 40.0, false);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 100.0);
    assert!(!dead);
}

#[test]
fn a_unit_turns_to_its_victim_before_it_fires() {
    use iron_dunes_logic::player::PlayerType;
    for turner in [&b"InPlaceTurner"[..], &b"WideTurner"[..]] {
        // Behind it, the shots wait for the half turn.
        let (.., result, (health, dead)) =
            run_a_mood_search_for(10, None, turner, PlayerType::Human, b"Picket", -40.0, false);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(health, 100.0);
        assert!(!dead);
        let (.., result, (health, dead)) = run_a_mood_search_for(
            300,
            None,
            turner,
            PlayerType::Human,
            b"Picket",
            -40.0,
            false,
        );
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(health, 0.0);
        assert!(dead);
    }
}

#[test]
fn a_shell_flies_to_its_victim_and_hurts_it_on_arrival() {
    use iron_dunes_logic::player::PlayerType;
    // At 5 a frame, 40 away takes the shell some 8 frames; it has not
    // arrived by frame 5, and has by frame 20.
    let (.., result, (health, _)) = run_a_mood_search_for(
        5,
        None,
        b"ShellTank",
        PlayerType::Human,
        b"ShellTarget",
        40.0,
        false,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 100.0);
    let (.., result, (health, dead)) = run_a_mood_search_for(
        20,
        None,
        b"ShellTank",
        PlayerType::Human,
        b"ShellTarget",
        40.0,
        false,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 70.0);
    assert!(!dead);
}

#[test]
fn a_missile_flies_to_its_victim_and_hurts_it_on_arrival() {
    use iron_dunes_logic::player::PlayerType;
    for unit in [&b"MissileTank"[..], &b"PlaceMissileTank"[..]] {
        let run = |frames| {
            run_a_mood_search_for(
                frames,
                None,
                unit,
                PlayerType::Human,
                b"ShellTarget",
                40.0,
                false,
            )
        };
        let (.., result, (health, _)) = run(5);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(health, 100.0);
        let (.., result, (health, dead)) = run(40);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(health, 70.0);
        assert!(!dead);
    }
}

#[test]
fn a_missile_diverts_to_a_flare_when_its_victim_has_countermeasures() {
    use iron_dunes_logic::player::PlayerType;
    let (.., result, (health, dead)) = run_a_mood_search_for(
        60,
        None,
        b"FlaredMissileTank",
        PlayerType::Human,
        b"FlaredTarget",
        40.0,
        false,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 100.0);
    assert!(!dead);
}

#[test]
fn a_stream_weapon_fires_again_on_its_stream() {
    use iron_dunes_logic::player::PlayerType;
    let (.., result, (health, _)) = run_a_mood_search_for(
        40,
        None,
        b"StreamTank",
        PlayerType::Human,
        b"ShellTarget",
        40.0,
        false,
    );
    assert!(result.is_ok(), "{result:?}");
    assert!(health < 70.0, "{health}");
}

#[test]
fn a_slow_shot_hurts_its_victim_once_it_has_had_time_to_arrive() {
    use iron_dunes_logic::player::PlayerType;
    let (.., result, (health, _)) = run_a_mood_search_for(
        5,
        None,
        b"SlowShooter",
        PlayerType::Human,
        b"ShellTarget",
        40.0,
        false,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 100.0);
    let (.., result, (health, _)) = run_a_mood_search_for(
        20,
        None,
        b"SlowShooter",
        PlayerType::Human,
        b"ShellTarget",
        40.0,
        false,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 70.0);
}

#[test]
fn a_stealthed_unit_is_shot_only_once_detected() {
    use iron_dunes_logic::player::PlayerType;
    let (.., result, (health, dead)) =
        run_a_mood_search(b"BlindPicket", PlayerType::Human, b"Sneak", 40.0, false);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 100.0);
    assert!(!dead);
    let (.., result, (health, dead)) =
        run_a_mood_search(b"DetectingPicket", PlayerType::Human, b"Sneak", 40.0, false);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 0.0);
    assert!(dead);
}

#[test]
fn a_computers_unit_goes_after_a_victim_out_of_its_range() {
    use iron_dunes_logic::player::PlayerType;
    // A computer's unit sees it and walks into range to kill it.
    let (.., result, (health, dead)) = run_a_mood_search_for(
        400,
        Some(0),
        b"Chaser",
        PlayerType::Computer,
        b"Picket",
        110.0,
        false,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 0.0);
    assert!(dead);
    // A player's unit does not leave its place for what it picks out itself.
    let (.., result, (health, dead)) = run_a_mood_search_for(
        400,
        None,
        b"Chaser",
        PlayerType::Human,
        b"Picket",
        110.0,
        false,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(health, 100.0);
    assert!(!dead);
}

#[test]
fn a_mood_check_comes_at_the_check_rate_and_finds_no_one_out_of_range() {
    use iron_dunes_logic::player::PlayerType;
    let (next, offset, result) =
        look_for_a_mood_target(b"Picket", PlayerType::Computer, b"Picket", 150.0);
    assert!(result.is_ok(), "{result:?}");
    // The check after the last in 50 frames, every 20 after the first
    // offset by at most half that.
    assert!((50..=80).contains(&next), "{next}");
    assert!(!offset);
}

#[test]
fn a_mood_search_goes_as_far_as_the_units_abilities_and_the_enemys_kind() {
    use iron_dunes_logic::player::PlayerType;
    let judged = "attacking a mood target";
    #[track_caller]
    fn err(result: std::io::Result<()>) -> String {
        result.unwrap_err().to_string()
    }

    // An armed unit reaches an enemy soldier in range.
    let (.., result) = look_for_a_mood_target(b"Picket", PlayerType::Human, b"Picket", 40.0);
    assert_eq!(err(result), judged);
    // Nothing to attack with, nothing to look for.
    let (.., result) = look_for_a_mood_target(b"Pacifist", PlayerType::Human, b"Picket", 40.0);
    assert!(result.is_ok(), "{result:?}");
    // Only a computer player acquires any enemy building.
    let (.., result) = look_for_a_mood_target(b"Picket", PlayerType::Human, b"Outhouse", 40.0);
    assert!(result.is_ok(), "{result:?}");
    let (.., result) = look_for_a_mood_target(b"Picket", PlayerType::Computer, b"Outhouse", 40.0);
    assert_eq!(err(result), judged);
    // A passenger looks as far as its weapon, if its transport lets it (and
    // aims from inside; the bus itself never attacks).
    let (.., result) = look_for_a_mood_target(b"OpenBus", PlayerType::Human, b"Picket", 55.0);
    assert!(result.is_ok(), "{result:?}");
    let (.., result) = look_for_a_mood_target(b"OpenBus", PlayerType::Human, b"Picket", 150.0);
    assert!(result.is_ok(), "{result:?}");
    let (.., result) = look_for_a_mood_target(b"ClosedBus", PlayerType::Human, b"Picket", 55.0);
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn a_hill_blocks_the_line_of_sight_over_the_terrain() {
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let mut data = vec![0; 41 * 41];
    for row in data.chunks_mut(41) {
        row[20] = 100;
    }
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data,
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let (west, east) = ([50.0, 100.0], [350.0, 100.0]);
    let at = |[x, y]: [f32; 2], z: f32| [x, y, z];
    assert!(!terrain.is_clear_line_of_sight(at(west, 10.0), at(east, 10.0)));
    assert!(terrain.is_clear_line_of_sight(at(west, 100.0), at(east, 100.0)));
    assert!(terrain.is_clear_line_of_sight(at(west, 10.0), at([100.0, 100.0], 10.0)));
}

#[test]
fn a_hurt_computer_soldier_heads_into_a_heal_pad() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiState, AiStateId, CommandSource, ModuleState};
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::player::PlayerType;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1].player_type = PlayerType::Computer;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let pad_template = data.things.find_index(b"HealPad").unwrap();
    let soldier_template = data.things.find_index(b"HurtSoldier").unwrap();
    let pad = new_object(&mut list, &mut ctx, pad_template, player, 0).unwrap();
    let soldier = new_object(&mut list, &mut ctx, soldier_template, player, 0).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, pad, [205.0, 205.0, 0.0]).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, soldier, [105.0, 205.0, 0.0]).unwrap();
    let module = pathfind::ai_module(&list, soldier).unwrap();
    let ai = |list: &ObjectList| -> AiState {
        match &list.objects[soldier].modules[module].state {
            ModuleState::Ai(ai) => ai.as_ref().clone(),
            _ => unreachable!(),
        }
    };

    // Its first scan, on frame 1, enters the pad, ignored as an obstacle
    // and heading for its position; the path follows that frame.
    let pad_id = list.objects[pad].id;
    for _ in 0..2 {
        let err = update_objects(&mut list, &mut ctx);
        assert!(err.is_ok(), "{err:?}");
    }
    let state = ai(&list);
    let machine = state.machine.as_ref().unwrap();
    let AiStateId::Enter(enter) = &machine.state else {
        panic!("not entering: {:?}", machine.state);
    };
    assert_eq!(enter.goal, pad_id);
    assert_eq!(enter.move_to.goal_position, [205.0, 205.0, 0.0]);
    assert!(!enter.move_to.adjusts_destination);
    assert_eq!(machine.goal_position, [205.0, 205.0, 0.0]);
    assert_eq!(state.ignore_obstacle, pad_id);
    assert_eq!(state.last_command_source, CommandSource::Ai);
    assert!(state.is_moving() && state.path.is_some());
    let current = state.current_locomotor.unwrap();
    assert_ne!(
        state.locomotor_set.locomotors[current].flags
            & iron_dunes_logic::locomotor::ALLOW_INVALID_POSITION,
        0
    );

    // A pad being sold turns it away: it goes idle, no longer ignoring the
    // pad, and may stand only where it may.
    list.objects[pad].status |= 1 << 19;
    let err = update_objects(&mut list, &mut ctx);
    assert!(err.is_ok(), "{err:?}");
    let state = ai(&list);
    assert!(state.is_idle() && !state.is_moving());
    assert_eq!(state.ignore_obstacle, 0);
    assert_eq!(
        state.locomotor_set.locomotors[current].flags
            & iron_dunes_logic::locomotor::ALLOW_INVALID_POSITION,
        0
    );
}

#[test]
fn a_move_waits_for_the_path_the_pathfinder_finds() {
    use iron_dunes_logic::ai::moving::ai_move_to_position;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource, LocomotorGoalType, ModuleState};
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let walker = data.things.find_index(b"Walker").unwrap();
    let made = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    list.objects[made].position = [101.3, 57.8, 0.0];
    let module = pathfind::ai_module(&list, made).unwrap();
    let ai = |list: &ObjectList| match &list.objects[made].modules[module].state {
        ModuleState::Ai(ai) => ai.as_ref().clone(),
        _ => unreachable!(),
    };

    // Told by the AI to move, the idle unit enters the move-to state. A
    // human player's unit may not end a move outside the logical extent,
    // which is only the first cell before the pathfinder's first update:
    // the spiral around the destination reaches it, so the destination
    // moves there, and the unit claims it. The path is queued.
    ai_move_to_position(
        &mut list,
        &mut ctx,
        made,
        module,
        [73.0, 42.0, 0.0],
        CommandSource::Ai,
    )
    .unwrap();
    let state = ai(&list);
    let machine = state.machine.clone().unwrap();
    assert_eq!(machine.goal_position, [73.0, 42.0, 0.0]);
    let AiStateId::MoveTo(move_to) = machine.state else {
        panic!("not moving");
    };
    assert_eq!(move_to.goal_position, [5.0, 5.0, 0.0]);
    assert!(move_to.waiting_for_path && move_to.adjusts_destination);
    assert!(state.is_moving() && state.waiting_for_path && state.is_final_goal);
    assert_eq!(state.requested_destination, [5.0, 5.0, 0.0]);
    assert_eq!(state.pathfind_goal_cell, [0, 0]);
    assert_eq!(list.pathfinder.queue, [list.objects[made].id]);

    // Its update waits for the path, noting the frame.
    let err = update_objects(&mut list, &mut ctx);
    assert!(err.is_ok(), "{err:?}");

    // The pathfinder's update, with the logical extent now the map's,
    // finds the path: the cells on the straight line to the goal are
    // tried first, at half a step's cost each, so the path follows that
    // line's cells, back from the goal to the unit's feet; the unit
    // walks straight from its feet to the goal. It stops waiting, and
    // its locomotor heads along the path.
    assert_eq!(list.pathfinder.logical_extent, [[0, 0], [19, 19]]);
    assert!(list.pathfinder.queue.is_empty());
    let state = ai(&list);
    assert!(!state.waiting_for_path);
    assert_eq!(state.locomotor_goal, LocomotorGoalType::PositionOnPath);
    let path = state.path.clone().unwrap();
    let mut nodes = Vec::new();
    let mut node = path.first();
    while let Some(n) = node {
        nodes.push(path.nodes[n].position);
        node = path.nodes[n].next;
    }
    let cells = [
        (10, 4),
        (9, 4),
        (8, 4),
        (8, 3),
        (7, 3),
        (6, 3),
        (6, 2),
        (5, 2),
        (4, 2),
        (4, 1),
        (3, 1),
        (2, 1),
        (2, 0),
        (1, 0),
        (0, 0),
    ];
    let mut expected = vec![[101.3, 57.8, 0.0]];
    expected.extend(cells.map(|(x, y)| [x as f32 * 10.0 + 5.0, y as f32 * 10.0 + 5.0, 0.0]));
    assert_eq!(nodes, expected);
    let first = path.first().unwrap();
    assert_eq!(path.nodes[first].next_optimized, path.last());
    assert!(path.is_optimized && !path.blocked_by_ally);
    // The search gave back the cells on its lists, keeping only the
    // goal's.
    assert_eq!(list.pathfinder.cumulative_cells_allocated, 22);
    assert_eq!(list.pathfinder.infos_in_use, 1);

    // The move state takes the path, and measures how far the unit has
    // left along it: from its feet, the path's end is in a clear line,
    // so the unit heads straight there. The locomotor then heads for the
    // same point, which comes back from the path's cache, and moves
    // toward it; without physics, the unit stays where it is.
    ctx.frame = 1;
    let err = update_objects(&mut list, &mut ctx);
    assert!(err.is_ok(), "{err:?}");
    assert_eq!(list.objects[made].position, [101.3, 57.8, 0.0]);
    let state = ai(&list);
    let AiStateId::MoveTo(move_to) = state.machine.clone().unwrap().state else {
        panic!("not moving");
    };
    assert!(!move_to.waiting_for_path && !move_to.try_one_more_repath);
    assert_eq!(move_to.path_timestamp, 1);
    assert_eq!(move_to.path_goal_position, [5.0, 5.0, 0.0]);
    assert_eq!(state.pathfind_goal_cell, [0, 0]);
    let path = state.path.unwrap();
    let (dx, dy) = (5.0f32 - 101.3, 5.0f32 - 57.8);
    assert!(path.cpop_valid);
    assert_eq!(path.cpop_in, [101.3, 57.8, 0.0]);
    assert_eq!(path.cpop_out.pos_on_path, [5.0, 5.0, 0.0]);
    assert_eq!(path.cpop_out.dist_along_path, (dx * dx + dy * dy).sqrt());
    assert_eq!(path.cpop_countdown, 19);
}

#[test]
fn physics_rests_objects_on_the_ground_and_lets_others_fall() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::ModuleState;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    let tank = data.things.find_index(b"Barrel").unwrap();
    let resting = new_object(&mut list, &mut ctx, tank, player, 0).unwrap();
    list.objects[resting].position = [50.0, 50.0, 0.0];
    list.objects[resting].orientation = 0.7;
    // The transform is the angle's, as `setOrientation` builds it.
    list.objects[resting].rotation = None;
    let falling = new_object(&mut list, &mut ctx, tank, player, 0).unwrap();
    list.objects[falling].position = [150.0, 150.0, 5.0];
    let physics = |list: &ObjectList, object: usize| {
        let module = list.objects[object]
            .modules
            .iter()
            .find(|m| matches!(m.state, ModuleState::Physics(_)))
            .unwrap();
        let ModuleState::Physics(p) = &module.state else {
            unreachable!()
        };
        (p.as_ref().clone(), module.update.unwrap().next_call_frame())
    };
    // First called on frame 1.
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();

    // Gravity's pull is taken back by the ground; at rest, the module
    // sleeps forever. The transform set again gives the orientation as
    // its rotation's atan2.
    let (p, next) = physics(&list, resting);
    assert_eq!((p.vel, p.accel, p.prev_accel[2]), ([0.0; 3], [0.0; 3], 0.0));
    assert_eq!(next, UPDATE_SLEEP_FOREVER);
    let angle = (f64::from(0.7f32.sin()).atan2(f64::from(0.7f32.cos()))) as f32;
    assert_eq!(list.objects[resting].orientation, angle);
    assert_eq!(list.objects[resting].position, [50.0, 50.0, 0.0]);

    // One above the ground falls a unit a frame, faster each frame.
    let (p, next) = physics(&list, falling);
    assert_eq!(
        (p.vel, list.objects[falling].position[2]),
        ([0.0, 0.0, -1.0], 4.0)
    );
    assert_eq!(next, 2);
    update_objects(&mut list, &mut ctx).unwrap();
    let (p, _) = physics(&list, falling);
    assert_eq!((p.vel[2], list.objects[falling].position[2]), (-2.0, 2.0));
    // It lands next frame, too slowly to be hurt, the ground taking back
    // the speed it had left to fall.
    let health = iron_dunes_logic::body::health(&list.objects[falling]);
    update_objects(&mut list, &mut ctx).unwrap();
    let (p, _) = physics(&list, falling);
    assert_eq!((p.vel[2], list.objects[falling].position[2]), (-2.0, 0.0));
    assert_eq!(
        iron_dunes_logic::body::health(&list.objects[falling]),
        health
    );
    update_objects(&mut list, &mut ctx).unwrap();
    let (p, next) = physics(&list, falling);
    assert_eq!((p.vel[2], list.objects[falling].position[2]), (0.0, 0.0));
    assert_eq!(next, UPDATE_SLEEP_FOREVER);
}

#[test]
fn idle_turrets_sleep_until_the_mood_check_or_their_scan() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::ModuleState;
    use iron_dunes_logic::pathfind;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let mut list = ObjectList::default();
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 40,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let soldier = data.things.find_index(b"Soldier").unwrap();
    let made = new_object(&mut list, &mut ctx, soldier, player, 0).unwrap();
    let turrets = |list: &ObjectList| {
        list.objects[made]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Ai(ai) => Some(ai.turrets.clone()),
                _ => None,
            })
            .unwrap()
    };
    let scan = turrets(&list)[0].as_ref().unwrap().next_idle_scan;
    // Scans come 1 to 2 seconds out, after the mood check at frame 40.
    assert!((30..=60).contains(&scan));
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let [main, alt] = turrets(&list);
    let (main, alt) = (main.unwrap(), alt.unwrap());
    let wake = scan.min(40);
    assert_eq!((main.sleep_until, main.machine_sleep_till), (wake, wake));
    // The disabled turret sleeps forever.
    assert_eq!(
        alt.sleep_until,
        1 + iron_dunes_logic::update::UPDATE_SLEEP_FOREVER
    );
}

#[test]
fn an_empty_garrison_and_dock_wait_while_a_derrick_deposits_money() {
    use iron_dunes_logic::deposit::AutoDeposit;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::ModuleState;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let mut list = ObjectList::default();
    let player = players.players[1].default_team;
    let money = players.players[1].money;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.02,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let derrick = data.things.find_index(b"Derrick").unwrap();
    let made = new_object(&mut list, &mut ctx, derrick, player, 0).unwrap();
    let deposit = |list: &ObjectList| {
        list.objects[made]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::AutoDeposit(d) => Some(d.clone()),
                _ => None,
            })
            .unwrap()
    };
    // 100 ms is 3 frames.
    assert_eq!(
        deposit(&list),
        AutoDeposit {
            deposit_on_frame: 3,
            award_initial_capture_bonus: false,
            initialized: false,
        }
    );
    for _ in 0..3 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert_eq!(ctx.players.players[1].money, money);
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(ctx.players.players[1].money, money + 10);
    assert_eq!(ctx.players.players[1].money_earned, 10);
    assert_eq!(
        deposit(&list),
        AutoDeposit {
            deposit_on_frame: 6,
            award_initial_capture_bonus: true,
            initialized: true,
        }
    );
    // The boost, once the player has its upgrade; the score counts only
    // the amount.
    let boost = ctx.upgrades.find(b"Upgrade_Boost", ctx.name_keys).unwrap();
    ctx.players.players[1].upgrades_completed |= iron_dunes_logic::upgrade::template_mask(boost);
    for _ in 0..3 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert_eq!(ctx.players.players[1].money, money + 25);
    assert_eq!(ctx.players.players[1].money_earned, 20);
    // The dock and the garrison update every frame; the regeneration,
    // at full health, slept forever after its first update.
    let next = |tag: &[u8]| {
        let template = &data.things.templates[derrick];
        let i = template
            .behavior_modules
            .iter()
            .position(|m| m.tag == tag)
            .unwrap();
        list.objects[made]
            .modules
            .iter()
            .find(|m| m.kind == ModuleKind::Behavior(i))
            .unwrap()
            .update
            .unwrap()
            .next_call_frame()
    };
    assert_eq!(next(b"ModuleTag_Dock"), 7);
    assert_eq!(next(b"ModuleTag_Garrison"), 7);
    assert_eq!(next(b"ModuleTag_Regen"), UPDATE_SLEEP_FOREVER);
}

#[test]
fn an_ocl_update_starts_its_timer_with_a_logic_random_delay() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::ModuleState;
    use iron_dunes_logic::ocl::OclUpdate;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let mut list = ObjectList::default();
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let spawner = data.things.find_index(b"Spawner").unwrap();
    let made = new_object(&mut list, &mut ctx, spawner, player, 0).unwrap();
    let mut expected = ctx.random.clone();
    let ocl = |list: &ObjectList| {
        list.objects[made]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Ocl(o) => Some(o.clone()),
                _ => None,
            })
            .unwrap()
    };
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(ocl(&list), OclUpdate::default());
    // First called on frame 1, which only starts the timer: 30 to 60
    // frames.
    update_objects(&mut list, &mut ctx).unwrap();
    let delay = expected.inclusive_i32(30, 60) as u32;
    assert_eq!(
        ocl(&list),
        OclUpdate {
            next_creation_frame: 1 + delay,
            timer_started_frame: 1,
            ..OclUpdate::default()
        }
    );
    assert_eq!(*ctx.random, expected);
    // When the timer is up it starts again; this list makes nothing.
    while ctx.frame <= 1 + delay {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert_eq!(list.objects.len(), 1);
    let state = list.objects[made]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Ocl(state) => Some(state),
            _ => None,
        });
    assert_eq!(state.unwrap().timer_started_frame, 1 + delay);
}

#[test]
fn a_create_object_die_makes_its_list() {
    let count = std::cell::Cell::new(0);
    let dead = std::cell::Cell::new(None);
    run_frames(b"Phoenix", 4, |list, made, _| {
        if dead.get().is_none() {
            dead.set(Some(list.objects[made].id));
        }
        count.set(
            list.objects
                .iter()
                .filter(|o| Some(o.producer) == dead.get())
                .count(),
        );
    })
    .unwrap();
    assert_eq!(count.get(), 3);
}

#[test]
fn a_create_crate_die_makes_the_crates_it_qualifies_for() {
    let count = std::cell::Cell::new(0);
    let dead = std::cell::Cell::new(None);
    run_frames(b"Pinata", 4, |list, made, _| {
        if dead.get().is_none() {
            dead.set(Some(list.objects[made].id));
        }
        count.set(
            list.objects
                .iter()
                .filter(|o| Some(o.id) != dead.get())
                .count(),
        );
    })
    .unwrap();
    // Only the first: the dead is no hero and has no killer.
    assert_eq!(count.get(), 1);
}

#[test]
fn a_dead_transport_kills_a_rider_who_cannot_leave_and_lets_it_out() {
    let seen = std::cell::Cell::new(None);
    run_frames(b"Hearse", 6, |list, _, _| {
        if let Some(rider) = list.objects.get(1) {
            seen.set(Some((
                rider.contained_by,
                rider.effectively_dead,
                rider.disabled_mask,
                rider.status & (1 << 22 | 1 << 4),
                rider.position,
                list.partition.data[1].is_some(),
            )));
        }
    })
    .unwrap();
    let (contained_by, dead, disabled, status, position, registered) = seen.get().unwrap();
    assert_eq!(contained_by, None);
    // It has no AI, so it cannot get out alive.
    assert!(dead);
    assert_eq!(disabled, 0);
    assert_eq!(status, 0);
    assert!(registered);
    // Scattered to within half again the transport's radius.
    let reach = (position[0] * position[0] + position[1] * position[1]).sqrt();
    assert!((10.0..=15.0).contains(&reach), "{reach}");
}

#[test]
fn an_instant_death_runs_its_object_creation_list() {
    let made_objects = std::cell::RefCell::new(Vec::new());
    let fuse = std::cell::Cell::new(None);
    run_frames(b"Fuse", 4, |list, made, _| {
        if fuse.get().is_none() {
            fuse.set(Some(list.objects[made].id));
        }
        let fuse = fuse.get().unwrap();
        *made_objects.borrow_mut() = list
            .objects
            .iter()
            .filter(|o| o.producer == fuse)
            .map(|o| {
                let physics = o.modules.iter().find_map(|m| match &m.state {
                    ModuleState::Physics(p) => Some(p.flags & ALLOW_BOUNCE != 0),
                    _ => None,
                });
                (o.position[0], physics.unwrap())
            })
            .collect();
    })
    .unwrap();
    // Two where the fuse stands, offset, then one sent flying: it bounces.
    let made_objects = made_objects.into_inner();
    assert_eq!(made_objects.len(), 3);
    assert_eq!(made_objects[0], (5.0, false));
    assert_eq!(made_objects[1], (5.0, false));
    assert!(made_objects[2].1);
}

#[test]
fn an_idle_unit_finds_a_repulsor_within_its_vision() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let run = |repulsor_at: [f32; 3]| {
        let Game {
            mut data,
            mut players,
            mut teams,
        } = new_game(false);
        let height_map = WorldHeightMap {
            width: 41,
            height: 41,
            data: vec![0; 41 * 41],
            boundaries: vec![(40, 40)],
            ..WorldHeightMap::default()
        };
        let terrain = Terrain::new(&height_map, &[], false);
        let mut list = ObjectList::default();
        list.partition.init(&data.global_data, Some(&terrain));
        let player = players.players[1].default_team;
        let mut random = Random::new(1);
        let mut keys = std::mem::take(&mut data.name_keys);
        let mut ctx = NewObjectContext {
            things: &data.things,
            locomotors: &data.locomotors,
            players: &mut players,
            teams: &mut teams,
            name_keys: &mut keys,
            random: &mut random,
            enable_repulsors: true,
            frame: 0,
            base_regen_health_percent_per_second: 0.0,
            force_idle_frames: 0,
            base_value_per_supply_box: 100,
            max_tunnel_capacity: 10,
            upgrades: &data.upgrades,
            commands: &data.commands,
            ai_data: &data.ai_data,
            weapons: &data.weapons,
            ocls: &data.ocls,
            fx_lists: &data.fx_lists,
            crates: &data.crates,
            ranks: &data.ranks,
            special_powers: &data.special_powers,
            sciences: &data.sciences,
            armors: &data.armor,
            player_templates: &data.player_templates,
            body: BodyGlobals::new(&data.global_data),
            minefield: MinefieldGlobals::new(&data.global_data),
            terrain: Some(&terrain),
            art: None,
        };
        pathfind::new_map(&mut list, &ctx);
        let scout = data.things.find_index(b"Scout").unwrap();
        let rock = data.things.find_index(b"Rock").unwrap();
        let made = new_object(&mut list, &mut ctx, scout, player, 0).unwrap();
        list.objects[made].position = [105.0, 105.0, 0.0];
        let repulsor = new_object(&mut list, &mut ctx, rock, player, 0).unwrap();
        list.objects[repulsor].position = repulsor_at;
        list.objects[repulsor].status |= 1 << 9;
        update_objects(&mut list, &mut ctx)?;
        update_objects(&mut list, &mut ctx)?;
        Ok::<bool, std::io::Error>(matches!(
            last_ai(&list.objects[made]).machine.as_ref().unwrap().state,
            iron_dunes_logic::module::AiStateId::MoveAwayFromRepulsors(_)
        ))
    };
    // Measured between the bounding circles (radii 5 and 1), but only in
    // the cells within the range's 101 (1 unit) cells: 104.5 between
    // centers is within 100 of the circles, yet its cells are too far.
    assert!(!run([211.0, 105.0, 0.0]).unwrap());
    assert!(!run([209.5, 105.0, 0.0]).unwrap());
    assert!(run([205.0, 105.0, 0.0]).unwrap());
}

/// Makes the named AI object for the player on frame 0, then runs the given
/// number of frames, checking it after it is made and after each frame; a
/// step that is not ported gives its frame and message.
fn run_frames(
    name: &[u8],
    frames: u32,
    check: impl Fn(&ObjectList, usize, u32),
) -> Result<(), (u32, String)> {
    run_frames_with(name, frames, |_| {}, check)
}

/// As `run_frames`, changing the players first.
fn run_frames_with(
    name: &[u8],
    frames: u32,
    setup: impl FnOnce(&mut PlayerList),
    check: impl Fn(&ObjectList, usize, u32),
) -> Result<(), (u32, String)> {
    run_frames_with_art(name, frames, setup, None, check)
}

/// [`run_frames_with`], with the art the asset manager loads.
fn run_frames_with_art(
    name: &[u8],
    frames: u32,
    setup: impl FnOnce(&mut PlayerList),
    art: Option<&std::cell::RefCell<ArtLibrary>>,
    check: impl Fn(&ObjectList, usize, u32),
) -> Result<(), (u32, String)> {
    run_frames_with_scripts(name, frames, setup, art, None, check)
}

/// [`run_frames_with_art`], with `Player_1`'s scripts running.
fn run_frames_with_scripts(
    name: &[u8],
    frames: u32,
    setup: impl FnOnce(&mut PlayerList),
    art: Option<&std::cell::RefCell<ArtLibrary>>,
    scripts: Option<ScriptList>,
    check: impl Fn(&ObjectList, usize, u32),
) -> Result<(), (u32, String)> {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::pathfind;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    setup(&mut players);
    let mut list = ObjectList::default();
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    if let Some(scripts) = &scripts {
        list.scripts = Some(iron_dunes_logic::script_engine::new_map(
            &teams,
            &mut keys,
            &mut random,
            &[None, Some(scripts)],
        ));
    }
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 1000,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art,
    };
    pathfind::new_map(&mut list, &ctx);
    let template = data.things.find_index(name).unwrap();
    let made = new_object(&mut list, &mut ctx, template, player, 0).unwrap();
    check(&list, made, ctx.frame);
    while ctx.frame < frames {
        let frame = ctx.frame;
        if let Err(e) = update_objects(&mut list, &mut ctx) {
            return Err((frame, e.to_string()));
        }
        check(&list, made, ctx.frame);
    }
    Ok(())
}

fn last_ai(object: &Object) -> &AiState {
    let module = object
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai(object, module)
}

#[test]
fn a_dozer_goes_clear_mines_and_gets_bored() {
    use iron_dunes_logic::module::DozerIdle;
    run_frames(b"Dozer", 6, |list, made, frame| {
        let o = &list.objects[made];
        // The constructor's idle state wants mines cleared.
        assert_eq!(o.weapon_set_flags, 1 << 8);
        let idle = last_ai(o).dozer.clone().unwrap();
        // Listed as an idle worker from its first update, on frame 1.
        // Bored once idle more than 3 frames, on frame 4, it finds nothing
        // to do and starts again.
        assert_eq!(
            idle,
            DozerIdle {
                idle_too_long_timestamp: if frame > 4 { 4 } else { 0 },
                is_marked_as_idle: frame > 1,
                idle_player_number: if frame > 1 { 1 } else { 0 },
                build_task: None,
                repair_task: None,
                primary: iron_dunes_logic::module::DozerPrimary::Idle,
                goal: 0,
                goal_position: [0.0; 3],
            }
        );
    })
    .unwrap();
}

#[test]
fn a_jet_placed_on_the_map_may_fly_and_returns_to_base_when_idle() {
    run_frames(b"Fighter", 40, |list, made, frame| {
        let o = &list.objects[made];
        let state = last_ai(o);
        let jet = state.jet.clone().unwrap();
        if frame <= 1 {
            // Taxiing as made.
            assert!(!jet.allow_air_loco);
            assert_eq!(state.current_locomotor_set, Some(5));
        } else {
            // No producer: its own position, flying on its normal set, and
            // back to base 30 frames after its first update, its timer
            // stopped as it goes.
            let return_to_base_frame = if frame <= 31 { 31 } else { 0 };
            if frame > 31 {
                assert!(state.is_moving);
            }
            assert!(jet.allow_air_loco);
            assert!(jet.has_producer_location);
            assert_eq!(jet.producer_location, o.position);
            assert_eq!(jet.return_to_base_frame, return_to_base_frame);
            assert_eq!(state.current_locomotor_set, Some(0));
        }
    })
    .unwrap();
}

#[test]
fn a_jet_on_a_flight_deck_taxis_and_heals_there() {
    use iron_dunes_logic::body::health;
    let last = std::cell::Cell::new(0.0);
    run_frames(b"DeckCarrier", 20, |list, made, frame| {
        let id = list.objects[made].id;
        let Some(jet) = list.objects.iter().position(|o| o.producer == id) else {
            assert!(frame < 5, "no jet by frame {frame}");
            return;
        };
        let o = &list.objects[jet];
        let state = last_ai(o);
        // Its space reserved, it may not fly, whatever it is told.
        assert!(!state.jet.as_ref().unwrap().allow_air_loco);
        assert_eq!(state.current_locomotor_set, Some(5));
        // 30 a second, each fifth of a second, while it idles.
        let gained = health(o) - last.get();
        assert!(gained == 0.0 || gained == 6.0 || last.get() == 0.0);
        last.set(health(o));
    })
    .unwrap();
    assert!(last.get() >= 56.0 && last.get() < 80.0, "{}", last.get());
}

#[test]
fn a_deletion_update_destroys_its_object_when_its_time_is_up() {
    run_frames(b"Fading", 10, |list, made, frame| {
        // MinLifetime is 100 milliseconds, or 3 frames.
        let status = list.objects[made].status;
        let gone = status & iron_dunes_logic::object::OBJECT_STATUS_DESTROYED != 0;
        assert_eq!(gone, frame > 3, "frame {frame}");
    })
    .unwrap();
}

#[test]
fn a_jet_lands_at_an_allied_airfield_parks_and_takes_off_when_told() {
    use iron_dunes_logic::ai::moving::ai_move_to_position;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let team = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let strip = data.things.find_index(b"AirStrip").unwrap();
    let fighter = data.things.find_index(b"Raptor").unwrap();
    let airfield = new_object(&mut list, &mut ctx, strip, team, 0).unwrap();
    let jet = new_object(&mut list, &mut ctx, fighter, team, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, airfield, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, jet, [120.0, 200.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let mut seen = Vec::new();
    let mut parked_on = None;
    let airfield_id = list.objects[airfield].id;
    for frame in 0..2400 {
        update_objects(&mut list, &mut ctx).unwrap();
        let state = last_ai(&list.objects[jet]);
        let name = match &state.machine.as_ref().unwrap().state {
            AiStateId::Idle => "idle",
            AiStateId::ReturningForLanding(_) => "returning",
            AiStateId::AwaitingRunway { landing: true } => "awaiting",
            AiStateId::JetFlight(_) => "landing",
            AiStateId::Taxi(_) => "taxi",
            AiStateId::ParkOrient => "orient",
            AiStateId::ReloadAmmo { .. } => "reload",
            other => panic!("{other:?}"),
        };
        if seen.last() != Some(&name) {
            seen.push(name);
        }
        if name == "idle" && seen.len() > 1 && !state.jet.as_ref().unwrap().allow_air_loco {
            parked_on = Some(frame);
            break;
        }
    }
    assert!(parked_on.is_some(), "{seen:?}");
    assert_eq!(
        seen,
        [
            "idle",
            "returning",
            "awaiting",
            "landing",
            "taxi",
            "orient",
            "reload",
            "idle"
        ]
    );
    assert_eq!(list.objects[jet].producer, airfield_id);
    let jet_id = list.objects[jet].id;
    let held = |list: &ObjectList| {
        list.objects[airfield]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::ParkingPlace(state) => Some(state.clone()),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(held(&list).spaces[0].object_in_space, jet_id);
    assert_eq!(held(&list).runways[0].in_use_by, 0);

    // Told to move, it keeps the command for after it has taken off.
    let module = list.objects[jet]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let goal = [400.0, 200.0, 0.0];
    ai_move_to_position(
        &mut list,
        &mut ctx,
        jet,
        module,
        goal,
        CommandSource::Script,
    )
    .unwrap();
    let jet_state = last_ai(&list.objects[jet]).jet.clone().unwrap();
    assert!(jet_state.has_pending_command);
    assert!(jet_state.takeoff_in_progress);
    let mut moved = false;
    for _ in 0..600 {
        update_objects(&mut list, &mut ctx).unwrap();
        let state = last_ai(&list.objects[jet]);
        if matches!(state.machine.as_ref().unwrap().state, AiStateId::MoveTo(_)) {
            moved = true;
            break;
        }
    }
    assert!(moved);
    let jet_state = last_ai(&list.objects[jet]).jet.clone().unwrap();
    assert!(jet_state.allow_air_loco && !jet_state.has_pending_command);
    // It keeps its space while airborne, by default.
    assert_eq!(held(&list).spaces[0].object_in_space, jet_id);
}

#[test]
fn a_winged_unit_above_the_terrain_circles_its_position() {
    // Lifted off, it flies at its least speed (a unit a frame, or up to
    // twice that on diagonals, where retail's forward speed reads low) and
    // keeps turning.
    let last = std::cell::Cell::new(0.0);
    run_frames(b"Glider", 60, |list, made, frame| {
        let o = &list.objects[made];
        let p = o
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Physics(p) => Some(p.as_ref().clone()),
                _ => None,
            })
            .unwrap();
        if frame == 0 {
            assert_eq!(o.position, [0.0, 0.0, 0.0]);
        }
        if frame > 30 {
            let speed = (p.vel[0] * p.vel[0] + p.vel[1] * p.vel[1]).sqrt();
            assert!((0.9..2.2).contains(&speed), "speed {speed} on {frame}");
            assert_ne!(o.orientation, last.get(), "turning on {frame}");
        }
        last.set(o.orientation);
    })
    .unwrap();
}

#[test]
fn a_hover_unit_lifts_toward_its_preferred_height() {
    // Its lift is 4 a frame squared against gravity's 1, its mass 2.
    run_frames(b"Hoverer", 30, |list, made, frame| {
        let o = &list.objects[made];
        let (p, next) = o
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Physics(p) => {
                    Some((p.as_ref().clone(), m.update.unwrap().next_call_frame()))
                }
                _ => None,
            })
            .unwrap();
        // The AI updates before physics, so physics, due on frame 1, takes
        // the lift that frame; it then stays awake while the object moves.
        let expected = match frame {
            // Made, then frame 0 runs nothing.
            0 | 1 => (0.0, 0.0, 0, 1),
            // Frame 1: the whole lift, less gravity; motive 10 frames.
            2 => (3.0000005, 3.0000005, 11, 2),
            // Frame 2: stopping in time needs only gravity: no lift.
            3 => (5.000001, 2.0000005, 11, 3),
            // Frame 3: the whole lift again, motive from now.
            4 => (10.000002, 5.000001, 13, 4),
            // Coasting up past the height of 10, then falling back to it.
            9 => (20.000004, 0.0, 13, 9),
            14 => (9.000004, -0.9999995, 23, 14),
            _ => return,
        };
        assert_eq!(
            (o.position[2], p.vel[2], p.motive_force_expires, next),
            expected,
            "frame {frame}"
        );
        assert_eq!(p.accel, [0.0; 3]);
    })
    .unwrap();
}

#[test]
fn a_worker_acts_as_a_dozer_and_gets_bored() {
    use iron_dunes_logic::module::DozerIdle;
    run_frames(b"Worker", 9, |list, made, frame| {
        let o = &list.objects[made];
        // Its dozer machine's idle state wants mines cleared from the
        // constructor on.
        assert_eq!(o.weapon_set_flags, 1 << 8);
        // Bored once idle more than 6 frames (200 ms), on frame 7.
        assert_eq!(
            last_ai(o).dozer.clone().unwrap(),
            DozerIdle {
                idle_too_long_timestamp: if frame > 7 { 7 } else { 0 },
                is_marked_as_idle: frame > 1,
                idle_player_number: if frame > 1 { 1 } else { 0 },
                build_task: None,
                repair_task: None,
                primary: iron_dunes_logic::module::DozerPrimary::Idle,
                goal: 0,
                goal_position: [0.0; 3],
            }
        );
    })
    .unwrap();
}

#[test]
fn supply_trucks_and_chinooks_turn_idle_from_busy() {
    use iron_dunes_logic::module::{ChinookFlightStatus, SupplyTruckState};
    for (name, chinook) in [
        (&b"Truck"[..], None),
        (b"Chinook", Some(ChinookFlightStatus::Flying)),
    ] {
        run_frames(name, 20, |list, made, frame| {
            let state = last_ai(&list.objects[made]);
            // Busy as made, with no AI for its transitions; idle from its
            // first update, on frame 1, with the AI.
            let expected = if frame > 1 {
                SupplyTruckState::Idle
            } else {
                SupplyTruckState::Busy
            };
            assert_eq!(state.supply_truck, Some(expected));
            assert_eq!(state.chinook, chinook);
            let module = list.objects[made]
                .modules
                .iter()
                .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
                .unwrap();
            let next = schedule(&list.objects[made], module).unwrap().0;
            assert_eq!(next, frame.max(1));
        })
        .unwrap();
    }
    // A worker's supply truck machine stays busy while it acts as a dozer.
    run_frames(b"Worker", 3, |list, made, _| {
        let state = last_ai(&list.objects[made]);
        assert_eq!(state.supply_truck, Some(SupplyTruckState::Busy));
    })
    .unwrap();
}

#[test]
fn an_innate_stealth_stealths_after_its_delay_unless_without_a_black_market() {
    let stealth = |list: &ObjectList, made: usize| {
        let o = &list.objects[made];
        let module = o
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Stealth { .. }))
            .unwrap();
        let ModuleState::Stealth {
            stealth_allowed_frame,
            next_black_market_check_frame,
            ..
        } = o.modules[module].state
        else {
            unreachable!()
        };
        let next = schedule(o, module).unwrap().0;
        (
            o.status & (1 << 16) != 0,
            stealth_allowed_frame,
            next_black_market_check_frame,
            next,
        )
    };
    // Allowed from frame 1 (3 frames after it was made), stealthed from
    // then, every frame.
    run_frames(b"Ghost", 10, |list, made, frame| {
        let (stealthed, allowed, _, next) = stealth(list, made);
        assert_eq!((stealthed, allowed), (frame > 3, 3), "frame {frame}");
        assert_eq!(next, frame.max(1));
    })
    .unwrap();
    // Without a black market it unstealths only on the frames it looks
    // for one: frame 1, then after 30 frames and a logic random 0 to 10
    // more (9, then 3); between them the rule does not apply, so it
    // stealths once its delay from the last look has passed.
    run_frames(b"Smuggler", 80, |list, made, frame| {
        let expected = match frame {
            0 | 1 => (false, 3, 0),
            2..=4 => (false, 4, 39),
            5..=40 => (true, 4, 39),
            41..=43 => (false, 43, 72),
            44..=73 => (true, 43, 72),
            74..=76 => (false, 76, 104),
            _ => (true, 76, 104),
        };
        let (stealthed, allowed, check, _) = stealth(list, made);
        assert_eq!((stealthed, allowed, check), expected, "frame {frame}");
    })
    .unwrap();
}

#[test]
fn a_hurt_unit_looks_for_a_heal_pad_between_its_scan_frames() {
    use iron_dunes_logic::player::PlayerType;
    let scans = |player_type| {
        let next = std::cell::RefCell::new(Vec::new());
        run_frames_with(
            b"Medic",
            10,
            |players| players.players[1].player_type = player_type,
            |list, made, _| {
                let o = &list.objects[made];
                next.borrow_mut().push(
                    o.modules
                        .iter()
                        .find_map(|m| match m.state {
                            ModuleState::AutoFindHealing { next_scan_frames } => {
                                Some(next_scan_frames)
                            }
                            _ => None,
                        })
                        .unwrap(),
                );
            },
        )
        .unwrap();
        next.into_inner()
    };
    // A human player's never scans.
    assert_eq!(scans(PlayerType::Human), [0; 11]);
    // A computer player's scans on frame 1, then every fourth frame (its 3
    // frames between); at half health it looks for a heal pad, finding
    // none.
    assert_eq!(
        scans(PlayerType::Computer),
        [0, 0, 3, 2, 1, 0, 3, 2, 1, 0, 3]
    );
}

#[test]
fn bone_fx_timers_draw_their_delays_from_the_logic_random_stream() {
    use iron_dunes_logic::bonefx::BoneFx;
    let timers = std::cell::RefCell::new(Vec::new());
    run_frames(b"Smokestack", 40, |list, made, _| {
        let state = list.objects[made]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::BoneFx(b) => Some(b.clone()),
                _ => None,
            })
            .unwrap();
        timers.borrow_mut().push(state);
    })
    .unwrap();
    // Replayed: on frame 1 the FX list's delay (3 to 6 frames) then the
    // OCL's (30) are drawn; the FX list's timer restarts each time it is
    // due. Nothing else draws (the object is made with the stream
    // untouched).
    let mut random = Random::new(1);
    let delay = |random: &mut Random, low: f32, high: f32| random.real_f32(low, high) as i32;
    let mut expected = BoneFx::default();
    let timers = timers.into_inner();
    assert_eq!(timers[0], expected);
    assert_eq!(timers[1], expected);
    for frame in 1..31 {
        if frame == 1 {
            expected.active = true;
            expected.next_fx_frame[0] = 1 + delay(&mut random, 3.0, 6.0);
            expected.next_ocl_frame[1] = 1 + delay(&mut random, 30.0, 30.0);
        }
        if expected.next_fx_frame[0] <= frame {
            expected.next_fx_frame[0] = frame + delay(&mut random, 3.0, 6.0);
        }
        assert_eq!(timers[frame as usize + 1], expected, "frame {frame}");
    }
    // The OCL's timer, 30 frames from frame 1, plays only once.
    assert_eq!(timers[32].next_ocl_frame[1], -1);
}

#[test]
fn an_assault_transport_with_a_container_takes_later_occupants_as_new_members() {
    for (name, latched) in [(&b"Assault"[..], false), (b"AssaultBay", true)] {
        run_frames(name, 5, |list, made, frame| {
            let state = last_ai(&list.objects[made]);
            let transport = state.assault_transport.as_ref().unwrap();
            assert_eq!(
                transport.new_occupants_are_new_members,
                latched && frame > 1
            );
            assert!(transport.members.is_empty());
        })
        .unwrap();
    }
}

#[test]
fn an_assault_transports_passengers_become_members_allowed_to_chase() {
    run_frames(b"AssaultLoaded", 4, |list, made, frame| {
        // The contain's first update, after the AI's, makes the payload,
        // so the AI's next finds them after its first pass, as new.
        if frame < 3 {
            return;
        }
        let state = last_ai(&list.objects[made]);
        let transport = state.assault_transport.as_ref().unwrap();
        assert_eq!(transport.members.len(), 2);
        for member in &transport.members {
            assert!(!member.healing);
            assert!(member.new_member);
            let rider = list.find(member.id).unwrap();
            assert_eq!(list.objects[rider].contained_by, Some(made));
            assert!(last_ai(&list.objects[rider]).allowed_to_chase);
        }
    })
    .unwrap();
}

#[test]
fn countermeasures_sleep_until_their_upgrade_is_active() {
    run_frames(b"Flares", 4, |list, made, frame| {
        let o = &list.objects[made];
        let module = o
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Countermeasures(_)))
            .unwrap();
        // Loaded with its volleys; due on frame 1, then asleep for good
        // without the upgrade.
        assert_eq!(
            o.modules[module].state,
            ModuleState::Countermeasures(Box::new(
                iron_dunes_logic::countermeasures::Countermeasures {
                    available: 6,
                    ..Default::default()
                }
            ))
        );
        let next = schedule(o, module).unwrap().0;
        let expected = if frame > 1 { UPDATE_SLEEP_FOREVER } else { 1 };
        assert_eq!(next, expected, "frame {frame}");
    })
    .unwrap();
}

#[test]
fn an_empty_transport_updates_every_frame() {
    run_frames(b"Humvee", 4, |list, made, frame| {
        let o = &list.objects[made];
        let module = o
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Transport(_)))
            .unwrap();
        let ModuleState::Transport(contain) = &o.modules[module].state else {
            unreachable!()
        };
        // The payload (none) is made on the first update, on frame 1;
        // then it is due every frame.
        assert_eq!(contain.payload_created, frame > 1, "frame {frame}");
        assert!(contain.contained.is_empty());
        assert_eq!(
            schedule(o, module).unwrap().0,
            frame.max(1),
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn an_idle_deploying_unit_stays_ready_to_move() {
    run_frames(b"Tomahawk", 4, |list, made, frame| {
        let o = &list.objects[made];
        let module = o
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Ai(_)))
            .unwrap();
        // Due every frame from frame 1, whatever its idle AI sleeps.
        assert_eq!(
            schedule(o, module).unwrap().0,
            frame.max(1),
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn an_idle_hacker_updates_every_frame() {
    run_frames(b"Hacker", 4, |list, made, frame| {
        let o = &list.objects[made];
        let module = o
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Ai(_)))
            .unwrap();
        assert_eq!(
            schedule(o, module).unwrap().0,
            frame.max(1),
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn a_neutral_spawner_sets_its_slaves_times_and_waits() {
    use iron_dunes_logic::spawn::NONE_SPAWNED_YET;
    // Made on the neutral player's team, which does not spawn.
    let neutral = |players: &mut PlayerList| {
        players.players[1].default_team = players.players[0].default_team;
    };
    run_frames_with(b"Nest", 20, neutral, |list, made, frame| {
        let o = &list.objects[made];
        let module = o
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Spawn(_)))
            .unwrap();
        let ModuleState::Spawn(spawn) = &o.modules[module].state else {
            unreachable!()
        };
        assert_eq!(spawn.spawn_count, NONE_SPAWNED_YET);
        if frame < 2 {
            assert!(spawn.replacement_times.is_empty());
            assert_eq!(spawn.frames_to_wait, 0);
        } else {
            // Without an initial burst, each slave's index. The check
            // runs on frame 1, then every half second.
            assert_eq!(spawn.replacement_times, [0, 1, 2]);
            let since = (frame - 2) as i32 % 15;
            assert_eq!(spawn.frames_to_wait, 15 - since, "frame {frame}");
        }
    })
    .unwrap();
}

/// A W3D file of one model and its tree, named `name`: a root, then
/// each bone on it with its translation and quaternion.
fn w3d_model(model: &str, bones: &[(&str, [f32; 3], [f32; 4])]) -> Vec<u8> {
    fn chunk(id: u32, sub: bool, data: &[u8]) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        out.extend((data.len() as u32 | if sub { 0x8000_0000 } else { 0 }).to_le_bytes());
        out.extend(data);
        out
    }
    fn name(s: &str, len: usize) -> Vec<u8> {
        let mut out = s.as_bytes().to_vec();
        out.resize(len, 0);
        out
    }
    let floats = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    let pivot = |n: &str, parent: u32, t: [f32; 3], q: [f32; 4]| {
        let mut out = name(n, 16);
        out.extend(parent.to_le_bytes());
        out.extend(floats(&t));
        out.extend(floats(&[0.0; 3]));
        out.extend(floats(&q));
        out
    };
    let mut pivots = vec![pivot(
        "ROOTTRANSFORM",
        u32::MAX,
        [0.0; 3],
        [0.0, 0.0, 0.0, 1.0],
    )];
    for &(n, t, q) in bones {
        pivots.push(pivot(n, 0, t, q));
    }
    let mut header = (4u32 << 16).to_le_bytes().to_vec();
    header.extend(name(model, 16));
    header.extend((pivots.len() as u32).to_le_bytes());
    header.extend(floats(&[0.0; 3]));
    let mut tree = chunk(0x101, false, &header);
    tree.extend(chunk(0x102, false, &pivots.concat()));
    let mut file = chunk(0x100, true, &tree);
    let mut header = (1u32 << 16).to_le_bytes().to_vec();
    header.extend(0u32.to_le_bytes());
    header.extend(name(model, 16));
    header.extend(name(model, 16));
    file.extend(chunk(0x700, true, &chunk(0x701, false, &header)));
    file
}

/// Art of one model, `Art\W3D\<model>.w3d`.
fn art_of(model: &str, w3d: Vec<u8>) -> std::cell::RefCell<ArtLibrary> {
    let file = format!("Art\\W3D\\{model}.w3d");
    std::cell::RefCell::new(ArtLibrary::new(move |name| {
        Ok(name
            .eq_ignore_ascii_case(file.as_bytes())
            .then(|| w3d.clone()))
    }))
}

/// `SITE`, whose tree has two spawn points: a quarter turn 10 to the
/// east, and 5 to the north.
fn site_w3d() -> Vec<u8> {
    let h = 0.5f32.sqrt();
    w3d_model(
        "SITE",
        &[
            ("SPAWNPOINT01", [10.0, 0.0, 2.0], [0.0, 0.0, h, h]),
            ("SPAWNPOINT02", [0.0, 5.0, 2.0], [0.0, 0.0, 0.0, 1.0]),
        ],
    )
}

#[test]
fn a_spawner_puts_its_slaves_on_its_spawn_points() {
    use iron_dunes_logic::spawn::NONE_SPAWNED_YET;
    let art = art_of("site", site_w3d());
    // GameData.ini makes the spawn points public, as the stock one does.
    art.borrow_mut().standard_public_bones = vec![b"SpawnPoint".to_vec()];
    run_frames_with_art(
        b"Site",
        40,
        |_| {},
        Some(&art),
        |list, made, frame| {
            let o = &list.objects[made];
            let module = o
                .modules
                .iter()
                .position(|m| matches!(m.state, ModuleState::Spawn(_)))
                .unwrap();
            let ModuleState::Spawn(spawn) = &o.modules[module].state else {
                unreachable!()
            };
            // The first check, on frame 1, makes the first slave; the next,
            // half a second on, the second; the third finds no free point.
            let made_by = match frame {
                0..=1 => 0,
                2..=16 => 1,
                _ => 2,
            };
            assert_eq!(spawn.spawn_ids.len(), made_by, "frame {frame}");
            let count = if made_by == 0 {
                NONE_SPAWNED_YET
            } else {
                made_by as u32
            };
            assert_eq!(spawn.spawn_count, count);
            // The times are set by the first update, on frame 1.
            let times = if frame < 2 { 0 } else { 3 - made_by };
            assert_eq!(spawn.replacement_times.len(), times);
            let expected = [
                ([10.0, 0.0, 0.0], std::f32::consts::FRAC_PI_2),
                ([0.0, 5.0, 0.0], 0.0),
            ];
            for (id, (at, angle)) in spawn.spawn_ids.iter().zip(expected) {
                let slave = &list.objects[list.find(*id).unwrap()];
                assert!(slave
                    .position
                    .iter()
                    .zip(at)
                    .all(|(a, b)| (a - b).abs() < 1e-5));
                assert!((slave.orientation - angle).abs() < 1e-5);
                assert_eq!(slave.producer, o.id);
                // Held, unselectable and enslaved.
                assert_ne!(slave.disabled_mask & 1 << 3, 0);
                assert_ne!(slave.status & 1 << 4, 0);
                let slaved = slave
                    .modules
                    .iter()
                    .find_map(|m| match m.state {
                        ModuleState::Slaved { slaver, .. } => Some(slaver),
                        _ => None,
                    })
                    .unwrap();
                assert_eq!(slaved, o.id);
            }
        },
    )
    .unwrap();
}

#[test]
fn a_disarming_shot_destroys_a_mine_and_spends_a_round() {
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let sweeper = data.things.find_index(b"Sweeper").unwrap();
    let field_mine = data.things.find_index(b"ClearableMine").unwrap();
    let shooter = new_object(&mut list, &mut ctx, sweeper, mine, 0).unwrap();
    let target = new_object(&mut list, &mut ctx, field_mine, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, target, [140.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = list.objects[shooter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_attack_object_with_max_shots(
        &mut list,
        &mut ctx,
        shooter,
        module,
        target,
        1,
        CommandSource::Dozer,
    )
    .unwrap();
    let gone = |list: &ObjectList| {
        list.objects[target].status & iron_dunes_logic::object::OBJECT_STATUS_DESTROYED != 0
    };
    for _ in 0..100 {
        update_objects(&mut list, &mut ctx).unwrap();
        if gone(&list) {
            break;
        }
    }
    assert!(gone(&list));
    let weapon = list.objects[shooter].weapon_set.weapons[0]
        .as_ref()
        .unwrap();
    assert_eq!(weapon.ammo_in_clip, 4);
    assert_eq!(weapon.last_fire_frame, 0);
}

#[test]
fn a_dead_slave_is_replaced_later() {
    run_frames(b"FleetingSite", 10, |list, made, frame| {
        let o = &list.objects[made];
        let spawn = o
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Spawn(spawn) => Some(spawn),
                _ => None,
            })
            .unwrap();
        // Made on frame 1 to live a few frames; then its replacement's
        // time joins the two still to come.
        if frame == 10 {
            assert!(spawn.spawn_ids.is_empty());
            assert_eq!(spawn.spawn_count, 0);
            assert_eq!(spawn.replacement_times.len(), 3);
            assert!(*spawn.replacement_times.last().unwrap() > 30);
        }
    })
    .unwrap();
}

#[test]
fn a_dying_spawner_kills_the_slaves_that_need_it_and_frees_them() {
    let art = art_of("site", site_w3d());
    art.borrow_mut().standard_public_bones = vec![b"SpawnPoint".to_vec()];
    let slave = std::cell::Cell::new(None);
    run_frames_with_art(
        b"DoomedSite",
        12,
        |_| {},
        Some(&art),
        |list, made, frame| {
            let o = &list.objects[made];
            if frame == 2 {
                let spawn = o
                    .modules
                    .iter()
                    .find_map(|m| match &m.state {
                        ModuleState::Spawn(spawn) => Some(spawn),
                        _ => None,
                    })
                    .unwrap();
                slave.set(list.find(spawn.spawn_ids[0]));
            }
            if frame == 12 {
                assert!(o.effectively_dead);
                let s = &list.objects[slave.get().unwrap()];
                assert!(s.effectively_dead);
                assert_eq!(s.producer, 0);
                let slaver = s
                    .modules
                    .iter()
                    .find_map(|m| match m.state {
                        ModuleState::Slaved { slaver, .. } => Some(slaver),
                        _ => None,
                    })
                    .unwrap();
                assert_eq!(slaver, 0);
                assert_eq!(s.status & 1 << 4, 0);
            }
        },
    )
    .unwrap();
}

#[test]
fn a_tunnel_puts_its_spawns_out_at_its_exit() {
    let art = art_of(
        "burrow",
        w3d_model(
            "BURROW",
            &[("EXITSTART", [8.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0])],
        ),
    );
    art.borrow_mut().standard_public_bones = vec![b"ExitStart".to_vec(), b"ExitEnd".to_vec()];
    let bit = |name| {
        let names = iron_dunes_data::module::MODEL_CONDITION_NAMES;
        1u128 << names.iter().position(|&n| n == name).unwrap()
    };
    let (opening, closing) = (bit("DOOR_1_OPENING"), bit("DOOR_1_CLOSING"));
    run_frames_with_art(
        b"Burrow",
        130,
        |_| {},
        Some(&art),
        |list, made, frame| {
            let o = &list.objects[made];
            let module = o
                .modules
                .iter()
                .position(|m| matches!(m.state, ModuleState::Spawn(_)))
                .unwrap();
            let ModuleState::Spawn(spawn) = &o.modules[module].state else {
                unreachable!()
            };
            // Through the tunnel's one door, always free: the first slave
            // by the first check, on frame 1, the second (whose time is
            // its index) half a second on.
            let made_by = match frame {
                0..=1 => 0,
                2..=16 => 1,
                _ => 2,
            };
            assert_eq!(spawn.spawn_ids.len(), made_by, "frame {frame}");
            for id in &spawn.spawn_ids {
                let mole = &list.objects[list.find(*id).unwrap()];
                assert_eq!(mole.position, [8.0, 0.0, 1.0]);
                assert_eq!(mole.orientation, 0.0);
                assert_eq!(mole.producer, o.id);
                assert_eq!(mole.contained_by, None);
            }
            // The door opens as each leaves and closes 90 frames after
            // the last, counting that frame (the tunnel updates after its
            // spawner).
            let door = match frame {
                0..=1 => 0,
                2..=105 => opening,
                _ => closing,
            };
            assert_eq!(o.module_conditions, door, "frame {frame}");
        },
    )
    .unwrap();
}

#[test]
fn a_tunnels_spawn_with_an_ai_follows_its_exit_path() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::object::set_position;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let burrow = data.things.find_index(b"GuardedBurrow").unwrap();
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let made = new_object(&mut list, &mut ctx, burrow, player, 0).unwrap();
    set_position(&mut list, &ctx, made, [100.0, 100.0, 0.0]).unwrap();
    // Frames 0 and 1; the first check, on frame 1, makes the guard.
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let tunnel = list.objects[made].id;
    let guard = list
        .objects
        .iter()
        .position(|o| o.producer == tunnel)
        .unwrap();
    let ai = last_ai(&list.objects[guard]);
    // Without art, both exit bones are the tunnel's position, where the
    // guard can stand.
    let end = list.objects[made].position;
    let machine = ai.machine.as_ref().unwrap();
    assert_eq!(list.objects[guard].position, end);
    assert_eq!(machine.goal_path, [end, end]);
    let AiStateId::FollowPath(state) = &machine.state else {
        panic!("{:?}", machine.state);
    };
    assert!(!state.exit_production);
    assert_eq!((state.index, state.retry_count), (0, 10));
    // The move's entry, adjusting the destination as the state was made
    // to, heads for the first point's cell's center.
    assert_eq!(state.move_to.goal_position, [105.0, 105.0, 0.0]);
    // Another point follows the first, at no distance: it goes no
    // further, and adjusts no more.
    assert!(!state.move_to.adjusts_destination);
    assert_eq!(ai.path_extra_distance, 0.0);
    assert_eq!(ai.ignore_obstacle, tunnel);
    assert_eq!(ai.ignore_collisions_until, 1 + 30);
    assert_eq!(ai.last_command_source, CommandSource::Ai);
    // Its path, asked for as the final goal, is found on frame 1.
    assert!(ai.is_final_goal);
    assert!(ai.path.is_some());
    // Out of the tunnel the guard is selectable again.
    assert_eq!(list.objects[guard].status & 1 << 4, 0);
}

#[test]
fn a_unit_in_a_footprint_takes_the_closest_path_out() {
    use iron_dunes_logic::ai::moving::ai_follow_path;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::object::set_position;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let structure = data.things.find_index(b"Minelayer").unwrap();
    let terrorist = data.things.find_index(b"Terrorist").unwrap();
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    // Placed with the map, a structure's footprint is an obstacle whose
    // cells are in no zone until the zones are calculated again, on
    // frame 2; a unit standing in it is told to leave, ignoring it.
    let made = new_object(&mut list, &mut ctx, structure, player, 0).unwrap();
    set_position(&mut list, &ctx, made, [100.0, 100.0, 0.0]).unwrap();
    let unit = new_object(&mut list, &mut ctx, terrorist, player, 0).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 100.0, 0.0]).unwrap();
    pathfind::new_map(&mut list, &ctx);
    let obstacle = list.objects[made].id;
    let module = list.objects[unit]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    let to = [150.0, 150.0, 0.0];
    ai_follow_path(
        &mut list,
        &mut ctx,
        unit,
        module,
        vec![to],
        obstacle,
        CommandSource::Ai,
        false,
    )
    .unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let ai = last_ai(&list.objects[unit]);
    // No path joins the footprint's zone to the destination's, so the
    // closest path is taken, and is to be tried again.
    assert!(ai.retry_path);
    let path = ai.path.as_ref().unwrap();
    // It reaches the destination's cell, which stays requested.
    assert_eq!(ai.requested_destination, [155.0, 155.0, 0.0]);
    let first = path.first().unwrap();
    let last = path.last().unwrap();
    assert_eq!(path.nodes[first].position, [100.0, 100.0, 0.0]);
    assert_eq!(path.nodes[last].position, [155.0, 155.0, 0.0]);
    assert_eq!(list.pathfinder.ignore_obstacle, 0);
}

#[test]
fn tunnels_join_their_players_tunnel_system() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = data.things.find_index(b"Tunnel").unwrap();
    let neutral = players.players[0].default_team;
    let player = players.players[1].default_team;
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let ids: Vec<u32> = (0..2)
        .map(|_| {
            let made = new_object(&mut list, &mut ctx, template, player, 0).unwrap();
            list.objects[made].id
        })
        .collect();
    new_object(&mut list, &mut ctx, template, neutral, 0).unwrap();
    // The neutral player, made by init alone, has no tunnel system.
    assert_eq!(
        players.players[1]
            .tunnel_system
            .as_ref()
            .map(|t| &t.tunnel_ids),
        Some(&ids)
    );
    assert_eq!(players.players[0].tunnel_system, None);
}

#[test]
fn an_empty_tunnel_updates_every_frame() {
    run_frames(b"Tunnel", 4, |list, made, frame| {
        let o = &list.objects[made];
        let module = o
            .modules
            .iter()
            .position(|m| matches!(m.kind, ModuleKind::Behavior(_)) && m.update.is_some())
            .unwrap();
        assert_eq!(
            schedule(o, module).unwrap().0,
            frame.max(1),
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn an_idle_terrorist_touching_a_vehicle_does_not_convert_it() {
    use iron_dunes_logic::partition;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let terrorist = data.things.find_index(b"Terrorist").unwrap();
    let jeep = data.things.find_index(b"Jeep").unwrap();
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let a = new_object(&mut list, &mut ctx, terrorist, player, 0).unwrap();
    let b = new_object(&mut list, &mut ctx, jeep, player, 0).unwrap();
    list.objects[a].position = [100.0, 100.0, 0.0];
    list.objects[b].position = [104.0, 100.0, 0.0];
    let before = list.objects[b].clone();
    // The jeep is a valid crate taker, but the terrorist has no goal
    // object to convert, so the crate stays and nothing changes.
    partition::update(&mut list, &mut ctx).unwrap();
    assert_eq!(list.objects[b].status, before.status);
    assert_eq!(list.objects[b].team, before.team);
    assert_eq!(list.objects[a].status & 1 << 1, 0, "not destroyed");
}

#[test]
fn an_idle_delivery_aircraft_dives_only_at_the_origin() {
    use iron_dunes_logic::ai::deliver::DiveState;
    // Made at the origin, where its target is until a delivery. Retail's
    // m_diveState is pre-dive as constructed, then one branch runs each
    // update: frame 1 enters the dive and sets precise Z, frame 2 ends it
    // and clears precise Z, and later frames stay post-dive.
    run_frames(b"Cargo", 4, |list, made, frame| {
        let state = last_ai(&list.objects[made]);
        let current = state.current_locomotor.expect("a current locomotor");
        let precise = state.locomotor_set.locomotors[current].flags & PRECISE_Z_POS != 0;
        let (expected_dive, expected_precise) = match frame {
            // The object's first AI update is scheduled for frame 1, so the
            // check after the frame-0 step still sees the constructed state.
            0 | 1 => (DiveState::Pre, false),
            2 => (DiveState::Diving, true),
            _ => (DiveState::Post, false),
        };
        assert_eq!(state.deliver_dive_state, expected_dive, "frame {frame}");
        assert_eq!(precise, expected_precise, "frame {frame} precise Z");
        assert!(state.deliver.is_none(), "frame {frame} stored a delivery");
    })
    .unwrap();
}

#[test]
fn an_idle_turret_scans_holds_and_recenters() {
    use iron_dunes_logic::module::TurretState;
    run_frames(b"Scanner", 9, |list, made, frame| {
        let turret = list.objects[made]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Ai(ai) => ai.turrets[0].clone(),
                _ => None,
            })
            .unwrap();
        // 20 degrees either way, within half a 60 degree turn a frame.
        assert!((turret.desired_angle.abs() - 20f32.to_radians()).abs() < 1e-6 || frame < 2);
        let state = turret.state;
        // Its first update (frame 1) scans at once; the next turns all the
        // way and holds for its 3 frames; then it recenters, back idle on
        // frame 6 to scan again on frame 7.
        let (expected, angle) = match frame {
            0 | 1 => (TurretState::Idle, 0.0),
            2 => (TurretState::IdleScan, 0.0),
            3..=5 => (TurretState::Hold, turret.desired_angle),
            6 => (TurretState::Recenter, turret.desired_angle),
            7 => (TurretState::Idle, 0.0),
            8 => (TurretState::IdleScan, 0.0),
            _ => (TurretState::Hold, turret.desired_angle),
        };
        assert_eq!((state, turret.angle), (expected, angle), "frame {frame}");
        if state == TurretState::Hold {
            assert_eq!(turret.hold_until, if frame < 9 { 5 } else { 11 });
        }
    })
    .unwrap();
}

#[test]
fn a_healthy_self_healer_sleeps_until_damaged() {
    // Its first heal comes 1 to 30 frames out; at full health it then
    // sleeps forever.
    run_frames(b"Medkit", 32, |list, made, frame| {
        let o = &list.objects[made];
        let module = o
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::AutoHeal { .. }))
            .unwrap();
        let next = schedule(o, module).unwrap().0;
        if frame == 0 {
            assert!((1..=30).contains(&next));
        }
        if frame == 31 {
            assert_eq!(next, UPDATE_SLEEP_FOREVER);
        }
    })
    .unwrap();
}

#[test]
fn a_hurt_self_healer_heals_at_its_delay() {
    // 5 at each pulse, 30 frames apart, the first up to 30 frames out.
    use iron_dunes_logic::body::health;
    run_frames(b"HurtMedkit", 90, |list, made, frame| {
        let healed = health(&list.objects[made]) - 50.0;
        assert_eq!(healed % 5.0, 0.0);
        if frame == 90 {
            assert!((10.0..=15.0).contains(&healed), "{healed}");
        }
    })
    .unwrap();
}

#[test]
fn a_mob_member_too_far_from_its_nexus_runs_back() {
    run_frames(b"MobNexus", 40, |list, made, frame| {
        let id = list.objects[made].id;
        let Some(member) = list.objects.iter().position(|o| o.producer == id) else {
            assert!(frame < 5, "no member by frame {frame}");
            return;
        };
        if frame == 40 {
            // Its first task, within 21 frames, finds the nexus standing.
            let state = last_ai(&list.objects[member]);
            assert_eq!(state.current_locomotor_set, Some(4));
            assert!(state.is_moving);
        }
    })
    .unwrap();
}

#[test]
fn a_demo_trap_scans_in_proximity_mode_and_waits_in_manual_mode() {
    use iron_dunes_logic::demo_trap::DemoTrap;
    for (name, slot) in [(b"DemoTrap".as_slice(), 1), (b"ManualTrap".as_slice(), 2)] {
        run_frames(name, 8, |list, made, frame| {
            let o = &list.objects[made];
            let ModuleState::DemoTrap(trap) = o
                .modules
                .iter()
                .map(|m| &m.state)
                .find(|s| matches!(s, ModuleState::DemoTrap(_)))
                .unwrap()
            else {
                unreachable!()
            };
            // The veteran set, with the mode's slot locked as current.
            assert_eq!(o.weapon_set_flags & 1, 1);
            assert_eq!((trap.current_slot, trap.weapon_set), (slot, Some(1)));
            // In proximity mode it scans on frame 1 (finding only itself,
            // a friend) and then every 3 frames; in manual mode the
            // countdown never restarts.
            let expected = match (slot, frame) {
                (1, 2..) => 3 - (frame as i32 - 2) % 4,
                _ => 0,
            };
            assert_eq!(
                *trap,
                DemoTrap {
                    next_scan_frames: expected,
                    detonated: false,
                    current_slot: slot,
                    weapon_set: Some(1),
                },
                "{} frame {frame}",
                String::from_utf8_lossy(name)
            );
        })
        .unwrap();
    }
}

#[test]
fn a_radar_completes_its_extension_after_the_done_frame() {
    use iron_dunes_logic::frame::update_objects;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let dish = data.things.find_index(b"Dish").unwrap();
    let player = players.players[1].default_team;
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let made = new_object(&mut list, &mut ctx, dish, player, 0).unwrap();
    let radar = |list: &ObjectList| list.objects[made].modules.last().unwrap().state.clone();
    // As a radar upgrade would extend it on frame 0, done on frame 3.
    list.objects[made].modules.last_mut().unwrap().state = ModuleState::Radar {
        radar_active: true,
        extend_done_frame: 3,
        extend_complete: false,
    };
    for frame in 0..5 {
        update_objects(&mut list, &mut ctx).unwrap();
        let done = frame > 3;
        assert_eq!(
            radar(&list),
            ModuleState::Radar {
                radar_active: true,
                extend_done_frame: if done { 0 } else { 3 },
                extend_complete: done,
            },
            "frame {frame}"
        );
    }
}

#[test]
fn a_dynamic_shroud_clearing_range_grows_holds_and_shrinks() {
    // 9 frames growing to 100 (after none's delay), held until the
    // shrink, 9 frames shrinking to 20, then set once more and asleep,
    // the range set every frame (at the origin, without relooking).
    use iron_dunes_logic::shroud_range::ShroudRangeState;
    run_frames(b"Scan", 40, |list, made, frame| {
        let o = &list.objects[made];
        let updates = frame.saturating_sub(1) as f32;
        let want = if updates <= 9.0 {
            100.0 * updates / 9.0
        } else if updates <= 18.0 {
            100.0
        } else if updates <= 27.0 {
            100.0 - 80.0 * (updates - 18.0) / 9.0
        } else {
            20.0
        };
        let range = if updates == 0.0 { 100.0 } else { want };
        assert!(
            (o.shroud_clearing_range - range).abs() < 1e-3,
            "frame {frame}: {} not {range}",
            o.shroud_clearing_range
        );
        let s = o
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::ShroudRange(s) => Some(s),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            s.state == ShroudRangeState::Sleeping,
            updates >= 28.0,
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn an_airfield_builds_its_empty_spaces_on_its_first_update() {
    run_frames(b"Airfield", 4, |list, made, frame| {
        let o = &list.objects[made];
        let state = o
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::ParkingPlace(state) => Some(state),
                _ => None,
            })
            .unwrap();
        let built = frame > 1;
        assert_eq!(state.got_info, built, "frame {frame}");
        assert_eq!(state.spaces.len(), if built { 6 } else { 0 });
        assert_eq!(state.runways.len(), if built { 3 } else { 0 });
    })
    .unwrap();
}

#[test]
fn a_point_defense_laser_scans_every_so_often() {
    // Scanning on its first update, then counting 3 frames down.
    run_frames(b"Laser", 9, |list, made, frame| {
        let o = &list.objects[made];
        let state = o
            .modules
            .iter()
            .find(|m| matches!(m.state, ModuleState::PointDefenseLaser { .. }))
            .map(|m| m.state.clone())
            .unwrap();
        let scan = match frame {
            0 | 1 => 0,
            f => 3 - (f as i32 - 2) % 4,
        };
        assert_eq!(
            state,
            ModuleState::PointDefenseLaser {
                best_target: iron_dunes_logic::object::INVALID_ID,
                in_range: false,
                next_scan_frames: scan,
                next_shot_available_in_frames: 0,
            },
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn a_hazard_cleaner_is_a_veteran_and_scans_every_so_often() {
    // Scanning on its first update, then counting 3 frames down.
    run_frames(b"Ambulance", 9, |list, made, frame| {
        let o = &list.objects[made];
        assert_eq!(o.weapon_set_flags, 1, "frame {frame}");
        let state = o
            .modules
            .iter()
            .find(|m| matches!(m.state, ModuleState::CleanupHazard { .. }))
            .map(|m| m.state.clone())
            .unwrap();
        let scan = match frame {
            0 | 1 => 0,
            f => 3 - (f as i32 - 2) % 4,
        };
        assert_eq!(
            state,
            ModuleState::CleanupHazard {
                best_target: iron_dunes_logic::object::INVALID_ID,
                next_scan_frames: scan,
                next_shot_available_in_frames: 0,
                in_range: false,
                move_range: 0.0,
                pos: [0.0; 3],
            },
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn an_ocl_after_cooldown_waits_for_its_current_weapon() {
    // With no weapon in its slot, never valid nor firing; with one, it
    // counts the weapon's shots (tests/fire_ocl.rs covers the firing).
    run_frames(b"Sprayer", 3, |_, _, _| {}).unwrap();
    run_frames(b"PrimarySprayer", 3, |_, _, _| {}).unwrap();
}

#[test]
fn an_empty_internet_hack_center_updates_as_a_transport() {
    run_frames(b"HackVan", 3, |list, made, frame| {
        let o = &list.objects[made];
        let contain = o
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Transport(c) => Some(c),
                _ => None,
            })
            .unwrap();
        assert_eq!(contain.payload_created, frame > 1, "frame {frame}");
    })
    .unwrap();
}

#[test]
fn a_floating_object_snaps_only_when_enabled() {
    // Disabled, it only bobs, which is the drawable's; enabled away from
    // water, the original reads an unset height, which the port answers
    // with zero.
    run_frames(b"Wreck", 3, |list, made, _| {
        assert_eq!(list.objects[made].position[2], 0.0);
    })
    .unwrap();
    run_frames(b"Buoy", 3, |list, made, _| {
        assert_eq!(list.objects[made].position[2], 0.0);
    })
    .unwrap();
}

#[test]
fn a_continuous_weapon_waits_for_its_damage_state() {
    // Pristine, its damaged weapon does not fire; it updates every frame.
    run_frames(b"Burner", 3, |list, made, frame| {
        let o = &list.objects[made];
        let module = o.modules.len() - 1;
        assert_eq!(
            schedule(o, module).unwrap().0,
            frame.max(1),
            "frame {frame}"
        );
    })
    .unwrap();
    // Hurt, its weapon fires whenever it is ready, on the same schedule.
    run_frames(b"HurtBurner", 3, |list, made, frame| {
        let o = &list.objects[made];
        let module = o.modules.len() - 1;
        assert_eq!(
            schedule(o, module).unwrap().0,
            frame.max(1),
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn a_spectre_deployment_waits_every_frame() {
    run_frames(b"Spectre", 3, |list, made, frame| {
        let o = &list.objects[made];
        let module = o.modules.len() - 1;
        assert_eq!(
            schedule(o, module).unwrap().0,
            frame.max(1),
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn an_enemy_near_scan_counts_down_and_finds_no_one_alone() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let lookout = data.things.find_index(b"Lookout").unwrap();
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let made = new_object(&mut list, &mut ctx, lookout, player, 0).unwrap();
    list.objects[made].position = [100.0, 100.0, 0.0];
    let state = |list: &ObjectList| match list.objects[made].modules.last().unwrap().state {
        ModuleState::EnemyNear {
            enemy_near,
            enemy_scan_delay,
        } => (enemy_near, enemy_scan_delay),
        _ => unreachable!(),
    };
    // A random delay of up to 3 frames first; from frame 1 it counts down
    // and scans (finding no enemy alone) at 0, waiting 3 frames again.
    let mut previous = state(&list).1;
    assert!(previous <= 3);
    update_objects(&mut list, &mut ctx).unwrap();
    for frame in 1..12 {
        update_objects(&mut list, &mut ctx).unwrap();
        let (near, delay) = state(&list);
        assert!(!near);
        let expected = if previous == 0 { 3 } else { previous - 1 };
        assert_eq!(delay, expected, "frame {frame}");
        previous = delay;
    }
}

#[test]
fn a_stealth_detector_alone_sleeps_its_rate() {
    // Due on the frame its constructor drew; finding no one, it then
    // sleeps its 15 frames each time.
    let first = std::cell::Cell::new(0);
    run_frames(b"Detector", 40, |list, made, frame| {
        let o = &list.objects[made];
        let module = o.modules.len() - 1;
        let next = schedule(o, module).unwrap().0;
        if frame == 0 {
            assert!((1..=15).contains(&next));
            first.set(next);
        }
        let w = first.get();
        let expected = if frame <= w {
            w
        } else {
            w + 15 * (frame - w).div_ceil(15)
        };
        assert_eq!(next, expected, "frame {frame}");
    })
    .unwrap();
}

#[test]
fn a_living_bridge_waits_every_frame() {
    run_frames(b"Span", 3, |list, made, frame| {
        let o = &list.objects[made];
        let module = o.modules.len() - 1;
        assert_eq!(
            schedule(o, module).unwrap().0,
            frame.max(1),
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn an_empty_bike_updates_as_a_transport() {
    run_frames(b"Bike", 3, |list, made, frame| {
        let o = &list.objects[made];
        let module = o
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Transport(_)))
            .unwrap();
        assert_eq!(
            schedule(o, module).unwrap().0,
            frame.max(1),
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn a_cargo_plane_drops_its_crates_on_parachutes_to_the_ground() {
    const DESTROYED: u128 = 1 << 1;
    const HELD: u32 = 1 << 3;
    run_frames(b"DropSite", 590, |list, _, frame| {
        let (plane, crates, chutes) = (1, [2, 4], [3, 5]);
        if frame == 310 {
            // Half again its delivery distance back from the target, at
            // its height, holding each chute with its crate.
            let at = list.objects[plane].position;
            assert!(at[0] < -60.0 && at[2] > 90.0);
            for (c, chute) in crates.into_iter().zip(chutes) {
                assert_eq!(list.objects[chute].contained_by, Some(plane));
                assert_eq!(list.objects[c].contained_by, Some(chute));
                assert_ne!(list.objects[c].disabled_mask & HELD, 0);
            }
        }
        if frame == 400 {
            // All dropped, the plane has left; off the map at once without
            // terrain. The chutes have opened, and have flown to the target.
            assert_ne!(list.objects[plane].status & DESTROYED, 0);
            for (c, chute) in crates.into_iter().zip(chutes) {
                let o = &list.objects[chute];
                assert_eq!(o.contained_by, None);
                assert!(o.position[0].abs() < 10.0 && o.position[2] > 10.0);
                assert_eq!(list.objects[c].contained_by, Some(chute));
            }
        }
        if frame == 590 {
            // Landed, each crate let go, its chute dead.
            for (c, chute) in crates.into_iter().zip(chutes) {
                assert_ne!(list.objects[chute].status & DESTROYED, 0);
                let o = &list.objects[c];
                assert_eq!(o.contained_by, None);
                assert_eq!(o.disabled_mask & HELD, 0);
                assert!(o.position[0].abs() < 10.0 && o.position[2].abs() < 1.0);
            }
        }
    })
    .unwrap();
}

/// A script parameter for tests: an integer, a real or a string.
fn int_parameter(int: i32) -> Parameter {
    Parameter {
        parameter_type: 0,
        initialized: true,
        int,
        real: 0.0,
        string: Vec::new(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

fn real_parameter(real: f32) -> Parameter {
    Parameter {
        real,
        ..int_parameter(0)
    }
}

fn name_parameter(name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..int_parameter(0)
    }
}

fn script(name: &[u8], conditions: Vec<Condition>, actions: Vec<ScriptAction>) -> Script {
    Script {
        name: name.to_vec(),
        comment: Vec::new(),
        condition_comment: Vec::new(),
        action_comment: Vec::new(),
        is_active: true,
        is_one_shot: false,
        easy: true,
        normal: true,
        hard: true,
        is_subroutine: false,
        delay_evaluation_seconds: 0,
        or_conditions: vec![conditions],
        actions,
        false_actions: Vec::new(),
    }
}

fn when(condition_type: i32, parameters: Vec<Parameter>) -> Condition {
    Condition {
        condition_type,
        parameters,
    }
}

fn then(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}

#[test]
fn scripts_run_timers_flags_and_subroutines_in_order() {
    use iron_dunes_map::script_templates::{action, condition};
    let is_true = || when(condition::CONDITION_TRUE, Vec::new());
    let start = Script {
        is_one_shot: true,
        ..script(
            b"Start",
            vec![is_true()],
            vec![
                then(
                    action::SET_TIMER,
                    vec![name_parameter(b"T"), int_parameter(3)],
                ),
                then(
                    action::SET_MILLISECOND_TIMER,
                    vec![name_parameter(b"M"), real_parameter(0.5)],
                ),
                then(
                    action::SET_COUNTER,
                    vec![name_parameter(b"C"), int_parameter(5)],
                ),
            ],
        )
    };
    // Fires once its timer has run out, then turns itself off.
    let fire = script(
        b"Fire",
        vec![when(condition::TIMER_EXPIRED, vec![name_parameter(b"T")])],
        vec![
            then(
                action::INCREMENT_COUNTER,
                vec![int_parameter(1), name_parameter(b"C")],
            ),
            then(
                action::SET_FLAG,
                vec![name_parameter(b"F"), int_parameter(1)],
            ),
            then(action::DISABLE_SCRIPT, vec![name_parameter(b"Fire")]),
        ],
    );
    let subroutine = Script {
        is_subroutine: true,
        ..script(
            b"Sub",
            vec![is_true()],
            vec![then(
                action::INCREMENT_COUNTER,
                vec![int_parameter(10), name_parameter(b"C")],
            )],
        )
    };
    // Run on the same frame, as it comes after what set its flag.
    let caller = Script {
        is_one_shot: true,
        ..script(
            b"Caller",
            vec![when(
                condition::FLAG,
                vec![name_parameter(b"F"), int_parameter(1)],
            )],
            vec![then(action::CALL_SUBROUTINE, vec![name_parameter(b"Sub")])],
        )
    };
    // Off until the counter passes 15, when its neighbour enables it.
    let off = Script {
        is_active: false,
        ..script(
            b"Off",
            vec![is_true()],
            vec![then(
                action::SET_FLAG,
                vec![name_parameter(b"Enabled"), int_parameter(1)],
            )],
        )
    };
    let enabler = script(
        b"Enabler",
        vec![when(
            condition::COUNTER,
            vec![name_parameter(b"C"), int_parameter(4), int_parameter(15)],
        )],
        vec![then(action::ENABLE_SCRIPT, vec![name_parameter(b"Off")])],
    );
    let scripts = ScriptList {
        scripts: vec![start, fire, subroutine, caller, off, enabler],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        6,
        |_| {},
        None,
        Some(scripts),
        |list, _, frame| {
            let engine = list.scripts.as_ref().unwrap();
            let c = engine.counter(b"C");
            match frame {
                // Set on the first update, not yet counted down.
                1 => {
                    assert_eq!(engine.counter(b"T"), Some(3));
                    // Half a second is 15.0 frames, and REAL_TO_INT_CEIL of an
                    // exact 15.0 is 16 (ea-BaseType.h:222-243,
                    // ea-ScriptEngine.cpp:6752).
                    assert_eq!(engine.counter(b"M"), Some(16));
                    assert_eq!(c, Some(5));
                }
                // The timer is at 1 after the third update.
                3 => assert_eq!(c, Some(5)),
                // At 0 on the fourth: the increment, the flag and the call.
                4 => {
                    assert_eq!(c, Some(16));
                    assert_eq!(engine.flag(b"F"), Some(true));
                    assert_eq!(engine.flag(b"Enabled"), None);
                }
                // Enabled by a later script, it runs on the next frame.
                5 => assert_eq!(engine.flag(b"Enabled"), Some(true)),
                // Fire and the caller did not run again.
                6 => {
                    assert_eq!(c, Some(16));
                    assert_eq!(engine.counter(b"T"), Some(-1));
                }
                _ => {}
            }
        },
    )
    .unwrap();
}

#[test]
fn counters_and_flags_past_the_limit_share_slot_zero() {
    // Retail's m_counters and m_flags hold 256 slots, slot 0 unnamed, so
    // allocateCounter and allocateFlag return 0 for every name past the
    // 255th (ScriptEngine.cpp:6130, :6268). ScriptEngine::update counts
    // down from slot 1, so a timer in slot 0 never expires. ShockWave's
    // six-AI defcon6 (sw15craft a3) names 257 counters, and China's
    // "Invasion Alert - Catch0" never fires in retail.
    use iron_dunes_map::script_templates::{action, condition};
    let mut fill = Vec::new();
    for i in 0..255 {
        let name = format!("C{i}");
        fill.push(then(
            action::SET_COUNTER,
            vec![name_parameter(name.as_bytes()), int_parameter(1)],
        ));
        let name = format!("F{i}");
        fill.push(then(
            action::SET_FLAG,
            vec![name_parameter(name.as_bytes()), int_parameter(0)],
        ));
    }
    fill.push(then(
        action::SET_TIMER,
        vec![name_parameter(b"Late"), int_parameter(2)],
    ));
    fill.push(then(
        action::SET_FLAG,
        vec![name_parameter(b"ExtraFlag"), int_parameter(1)],
    ));
    let start = Script {
        is_one_shot: true,
        ..script(
            b"Start",
            vec![when(condition::CONDITION_TRUE, Vec::new())],
            fill,
        )
    };
    let fire = script(
        b"Fire",
        vec![when(
            condition::TIMER_EXPIRED,
            vec![name_parameter(b"Late")],
        )],
        vec![then(
            action::SET_COUNTER,
            vec![name_parameter(b"C0"), int_parameter(99)],
        )],
    );
    // Another name past the limit reads the same slot.
    let shared = Script {
        is_one_shot: true,
        ..script(
            b"Shared",
            vec![when(
                condition::FLAG,
                vec![name_parameter(b"OtherFlag"), int_parameter(1)],
            )],
            vec![then(
                action::SET_COUNTER,
                vec![name_parameter(b"C1"), int_parameter(7)],
            )],
        )
    };
    let scripts = ScriptList {
        scripts: vec![start, fire, shared],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        6,
        |_| {},
        None,
        Some(scripts),
        |list, _, frame| {
            if frame == 0 {
                return;
            }
            let engine = list.scripts.as_ref().unwrap();
            assert_eq!(engine.counters.len(), 255);
            assert_eq!(engine.flags.len(), 255);
            assert_eq!(engine.counter(b"Late"), None);
            assert_eq!(engine.flag(b"ExtraFlag"), None);
            assert_eq!(engine.spare_counter.value, 2, "frame {frame}");
            assert!(engine.spare_counter.is_countdown_timer);
            assert!(engine.spare_flag.1);
            assert_eq!(engine.counter(b"C0"), Some(1), "frame {frame}");
            assert_eq!(engine.counter(b"C1"), Some(7));
        },
    )
    .unwrap();
}

#[test]
fn script_conditions_ask_of_named_objects_and_players() {
    use iron_dunes_map::script_templates::{action, condition};
    let set = |flag: &[u8]| {
        vec![then(
            action::SET_FLAG,
            vec![name_parameter(flag), int_parameter(1)],
        )]
    };
    // Player_1 has one dozer, none of the others, and no money.
    let has = script(
        b"Has",
        vec![when(
            condition::PLAYER_HAS_OBJECT_COMPARISON,
            vec![
                name_parameter(b"Player_1"),
                int_parameter(2),
                int_parameter(1),
                name_parameter(b"Dozer"),
            ],
        )],
        set(b"Has"),
    );
    let has_not = script(
        b"HasNot",
        vec![when(
            condition::PLAYER_HAS_OBJECT_COMPARISON,
            vec![
                name_parameter(b"Player_1"),
                int_parameter(2),
                int_parameter(1),
                name_parameter(b"Rock"),
            ],
        )],
        set(b"HasNot"),
    );
    // The current player's side, by <This Player>.
    let faction = script(
        b"Faction",
        vec![when(
            condition::SKIRMISH_PLAYER_FACTION,
            vec![name_parameter(b"<This Player>"), name_parameter(b"America")],
        )],
        set(b"Faction"),
    );
    // Nothing was ever named this.
    let destroyed = script(
        b"Destroyed",
        vec![when(
            condition::NAMED_DESTROYED,
            vec![name_parameter(b"Nobody")],
        )],
        set(b"Destroyed"),
    );
    let not_all_destroyed = script(
        b"AllDestroyed",
        vec![when(
            condition::PLAYER_ALL_DESTROYED,
            vec![name_parameter(b"Player_1")],
        )],
        set(b"AllDestroyed"),
    );
    let scripts = ScriptList {
        scripts: vec![has, has_not, faction, destroyed, not_all_destroyed],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        2,
        |_| {},
        None,
        Some(scripts),
        |list, _, frame| {
            if frame == 2 {
                let engine = list.scripts.as_ref().unwrap();
                assert_eq!(engine.flag(b"Has"), Some(true));
                assert_eq!(engine.flag(b"HasNot"), None);
                assert_eq!(engine.flag(b"Faction"), Some(true));
                assert_eq!(engine.flag(b"Destroyed"), None);
                assert_eq!(engine.flag(b"AllDestroyed"), None);
            }
        },
    )
    .unwrap();
}

#[test]
fn script_actions_set_money_relations_and_lists() {
    use iron_dunes_map::script_templates::action;
    // Scripts run in order, so this asks after the money has changed.
    let credits = script(
        b"Credits",
        vec![when(
            iron_dunes_map::script_templates::condition::PLAYER_HAS_CREDITS,
            vec![
                int_parameter(75),
                int_parameter(2),
                name_parameter(b"Player_1"),
            ],
        )],
        vec![then(
            action::SET_FLAG,
            vec![name_parameter(b"Credits"), int_parameter(1)],
        )],
    );
    let scripts = ScriptList {
        scripts: vec![
            script(
                b"Once",
                vec![when(
                    iron_dunes_map::script_templates::condition::CONDITION_TRUE,
                    Vec::new(),
                )],
                vec![
                    then(
                        action::PLAYER_SET_MONEY,
                        vec![name_parameter(b"Player_1"), int_parameter(100)],
                    ),
                    then(
                        action::PLAYER_GIVE_MONEY,
                        vec![name_parameter(b"Player_1"), int_parameter(-30)],
                    ),
                    then(
                        action::PLAYER_GIVE_MONEY,
                        vec![name_parameter(b"Player_1"), int_parameter(5)],
                    ),
                    then(
                        action::PLAYER_AFFECT_RECEIVING_EXPERIENCE,
                        vec![name_parameter(b"Player_1"), real_parameter(0.5)],
                    ),
                    then(
                        action::PLAYER_DISABLE_UNIT_CONSTRUCTION,
                        vec![name_parameter(b"Player_1")],
                    ),
                    then(
                        action::SCRIPTING_OVERRIDE_HULK_LIFETIME,
                        vec![real_parameter(2.0)],
                    ),
                ],
            ),
            credits,
        ],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        1,
        |_| {},
        None,
        Some(scripts),
        |list, _, frame| {
            if frame == 1 {
                let engine = list.scripts.as_ref().unwrap();
                assert_eq!(engine.flag(b"Credits"), Some(true));
                assert_eq!(list.hulk_max_lifetime_override, 60);
            }
        },
    )
    .unwrap();
}

#[test]
fn script_actions_set_a_teams_attitude_and_repulsor() {
    use iron_dunes_map::script_templates::{action, condition};
    let team = || name_parameter(b"teamPlayer_1");
    let scripts = ScriptList {
        scripts: vec![script(
            b"Once",
            vec![when(condition::CONDITION_TRUE, Vec::new())],
            vec![
                then(action::TEAM_SET_ATTITUDE, vec![team(), int_parameter(2)]),
                then(action::TEAM_SET_REPULSOR, vec![team(), int_parameter(1)]),
                then(action::TEAM_STOP, vec![team()]),
            ],
        )],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        1,
        |_| {},
        None,
        Some(scripts),
        |list, made, frame| {
            let o = &list.objects[made];
            if frame == 1 {
                assert_eq!(last_ai(o).attitude, 2);
                assert_ne!(o.status & 1 << 9, 0);
                assert_eq!(
                    last_ai(o).last_command_source,
                    iron_dunes_logic::module::CommandSource::Script
                );
            }
        },
    )
    .unwrap();
}

#[test]
fn script_attack_priority_sets_reach_the_team_and_new_buildability() {
    use iron_dunes_map::script_templates::{action, condition};
    let team = || name_parameter(b"teamPlayer_1");
    let set = || name_parameter(b"Set");
    let scripts = ScriptList {
        scripts: vec![
            script(
                b"Once",
                vec![when(condition::CONDITION_TRUE, Vec::new())],
                vec![
                    then(
                        action::SET_ATTACK_PRIORITY_THING,
                        vec![set(), name_parameter(b"Dozer"), int_parameter(7)],
                    ),
                    then(
                        action::SET_DEFAULT_ATTACK_PRIORITY,
                        vec![set(), int_parameter(3)],
                    ),
                    then(action::TEAM_APPLY_ATTACK_PRIORITY_SET, vec![team(), set()]),
                    then(
                        action::TECHTREE_MODIFY_BUILDABILITY_OBJECT,
                        vec![name_parameter(b"Dozer"), int_parameter(2)],
                    ),
                    then(
                        action::CHOOSE_VICTIM_ALWAYS_USES_NORMAL,
                        vec![int_parameter(1)],
                    ),
                ],
            ),
            // A power nothing has is never ready, and nothing noted it.
            script(
                b"Power",
                vec![when(
                    condition::SKIRMISH_SPECIAL_POWER_READY,
                    vec![name_parameter(b"Player_1"), name_parameter(b"NoSuchPower")],
                )],
                vec![then(
                    action::SET_FLAG,
                    vec![name_parameter(b"Power"), int_parameter(1)],
                )],
            ),
            script(
                b"Triggered",
                vec![when(
                    condition::PLAYER_TRIGGERED_SPECIAL_POWER,
                    vec![name_parameter(b"Player_1"), name_parameter(b"NoSuchPower")],
                )],
                vec![then(
                    action::SET_FLAG,
                    vec![name_parameter(b"Triggered"), int_parameter(1)],
                )],
            ),
        ],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        2,
        |_| {},
        None,
        Some(scripts),
        |list, made, frame| {
            if frame < 1 {
                return;
            }
            let engine = list.scripts.as_ref().unwrap();
            assert_eq!(engine.attack_infos.len(), 2);
            let info = &engine.attack_infos[1];
            assert_eq!(info.name, b"Set");
            assert_eq!(info.default_priority, 3);
            assert_eq!(info.priorities.get(&list.objects[made].template), Some(&7));
            assert_eq!(last_ai(&list.objects[made]).attack_info, Some(1));
            assert_eq!(
                list.buildable_overrides.get(&list.objects[made].template),
                Some(&2)
            );
            assert!(engine.choose_victim_always_uses_normal);
            assert_ne!(engine.flag(b"Power"), Some(true));
            assert_ne!(engine.flag(b"Triggered"), Some(true));
        },
    )
    .unwrap();
}

#[test]
fn script_actions_freeze_time_and_end_the_game() {
    use iron_dunes_map::script_templates::{action, condition};
    let is_true = || vec![when(condition::CONDITION_TRUE, Vec::new())];
    let flag = |name: &[u8]| vec![name_parameter(name), int_parameter(1)];
    // Frozen on the first update, thawed on the next, so a frame takes two.
    let scripts = ScriptList {
        scripts: vec![
            script(
                b"Thaw",
                vec![when(condition::FLAG, flag(b"Frozen"))],
                vec![then(action::UNFREEZE_TIME, Vec::new())],
            ),
            Script {
                is_one_shot: true,
                ..script(
                    b"Freeze",
                    is_true(),
                    vec![
                        then(action::FREEZE_TIME, Vec::new()),
                        then(action::SET_FLAG, flag(b"Frozen")),
                    ],
                )
            },
        ],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        1,
        |_| {},
        None,
        Some(scripts),
        |list, _, frame| {
            let engine = list.scripts.as_ref().unwrap();
            if frame == 1 {
                assert!(!engine.freeze_by_script);
                assert_eq!(engine.flag(b"Frozen"), Some(true));
            }
        },
    )
    .unwrap();
    // The game ends: the win is noted, and scripts stop as the timer runs.
    let scripts = ScriptList {
        scripts: vec![script(
            b"Win",
            is_true(),
            vec![then(action::VICTORY, Vec::new())],
        )],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        3,
        |_| {},
        None,
        Some(scripts),
        |list, _, frame| {
            let engine = list.scripts.as_ref().unwrap();
            if frame >= 1 {
                assert_eq!(engine.victorious, Some(true));
                assert_eq!(engine.end_game_timer, 120 - (frame as i32 - 1));
            }
        },
    )
    .unwrap();
}

#[test]
fn script_actions_give_a_unit_orders_by_name_and_change_its_flags() {
    use iron_dunes_map::script_templates::{action, condition};
    let team = || name_parameter(b"teamPlayer_1");
    let scripts = ScriptList {
        scripts: vec![script(
            b"Once",
            vec![when(condition::CONDITION_TRUE, Vec::new())],
            vec![
                then(
                    action::TEAM_AFFECT_OBJECT_PANEL_FLAGS,
                    vec![team(), name_parameter(b"AI Recruitable"), int_parameter(0)],
                ),
                then(
                    action::TEAM_AFFECT_OBJECT_PANEL_FLAGS,
                    vec![team(), name_parameter(b"Unsellable"), int_parameter(1)],
                ),
                then(
                    action::TEAM_AVAILABLE_FOR_RECRUITMENT,
                    vec![team(), int_parameter(0)],
                ),
                then(action::TEAM_SET_UNMANNED_STATUS, vec![team()]),
            ],
        )],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        1,
        |_| {},
        None,
        Some(scripts),
        |list, made, frame| {
            let o = &list.objects[made];
            if frame == 1 {
                assert!(!last_ai(o).is_recruitable);
                assert_ne!(o.disabled_mask & 1 << 5, 0);
                assert_eq!(o.team, 0, "the neutral default team");
            }
        },
    )
    .unwrap();
}

#[test]
fn a_sequential_script_runs_its_actions_in_turn_and_waits_when_told() {
    use iron_dunes_map::script_templates::{action, condition};
    let team = || name_parameter(b"teamPlayer_1");
    let set = |flag: &[u8]| {
        then(
            action::SET_FLAG,
            vec![name_parameter(flag), int_parameter(1)],
        )
    };
    let sequence = Script {
        is_subroutine: true,
        ..script(
            b"Sequence",
            Vec::new(),
            vec![
                set(b"First"),
                then(
                    action::TEAM_IDLE_FOR_FRAMECOUNT,
                    vec![team(), int_parameter(5)],
                ),
                set(b"Second"),
            ],
        )
    };
    let start = Script {
        is_one_shot: true,
        ..script(
            b"Start",
            vec![when(condition::CONDITION_TRUE, Vec::new())],
            vec![then(
                action::TEAM_EXECUTE_SEQUENTIAL_SCRIPT,
                vec![team(), name_parameter(b"Sequence")],
            )],
        )
    };
    let scripts = ScriptList {
        scripts: vec![sequence, start],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        8,
        |_| {},
        None,
        Some(scripts),
        |list, _, frame| {
            let engine = list.scripts.as_ref().unwrap();
            if frame >= 1 {
                assert_eq!(engine.flag(b"First"), Some(true));
            }
            // The first update starts the count; five more use it up.
            assert_eq!(engine.flag(b"Second") == Some(true), frame >= 6, "{frame}");
            assert_eq!(
                engine.sequential_scripts.is_empty(),
                frame == 0 || frame >= 6
            );
        },
    )
    .unwrap();
}

#[test]
fn a_bomb_truck_told_to_disguise_walks_up_takes_the_look_and_loses_it_when_detected() {
    use iron_dunes_logic::command_button::do_command_button_at_object;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let set_position = iron_dunes_logic::object::set_position;
    let truck = data.things.find_index(b"BombTruck").unwrap();
    let tank = data.things.find_index(b"DisguisedTankModel").unwrap();
    let unit = new_object(&mut list, &mut ctx, truck, mine, 0).unwrap();
    let neutral = ctx.players.players[0].default_team;
    let model = new_object(&mut list, &mut ctx, tank, neutral, 0).unwrap();
    set_position(&mut list, &ctx, unit, [50.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, model, [300.0, 200.0, 0.0]).unwrap();
    let step = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    let disguised_bit = iron_dunes_logic::death::status_bit("DISGUISED");
    let look = |list: &ObjectList| {
        list.objects[unit]
            .modules
            .iter()
            .find_map(|m| match m.state {
                ModuleState::Stealth {
                    disguise_as_template,
                    disguised,
                    enabled,
                    ..
                } => Some((disguise_as_template, disguised, enabled)),
                _ => None,
            })
            .unwrap()
    };
    // The template of the drawable `changeVisualDisguise` bound: what bones
    // and barrels are asked of while the look is on.
    let drawable = |list: &ObjectList| {
        list.objects[unit]
            .modules
            .iter()
            .find_map(|m| match m.state {
                ModuleState::Stealth {
                    drawable_template, ..
                } => Some(drawable_template),
                _ => None,
            })
            .unwrap()
    };
    let button = data
        .commands
        .find_button(b"Command_DisguiseAsTank")
        .unwrap();
    step(&mut list, &mut ctx);
    assert_eq!(look(&list), (None, false, false));
    assert_eq!(drawable(&list), None);
    do_command_button_at_object(
        &mut list,
        &mut ctx,
        unit,
        button,
        model,
        CommandSource::Script,
    )
    .unwrap();
    // It walks up first: too far to take the look yet.
    step(&mut list, &mut ctx);
    assert_eq!(look(&list).0, None);
    assert!(list.objects[unit].position[0] < 240.0);
    for _ in 0..600 {
        step(&mut list, &mut ctx);
        if look(&list).1 {
            break;
        }
    }
    // Close enough, the look is the tank's, by halfway through the change.
    assert!(list.objects[unit].position[0] > 200.0);
    assert_eq!(look(&list), (Some(tank), true, true));
    assert_ne!(list.objects[unit].status & disguised_bit, 0);
    assert_eq!(drawable(&list), Some(tank));
    for _ in 0..30 {
        step(&mut list, &mut ctx);
    }
    assert_eq!(look(&list), (Some(tank), true, true));
    let cooled = list.objects[unit]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::SpecialPower(timer) => Some(timer.available_on_frame),
            _ => None,
        })
        .unwrap();
    assert!(cooled > 0);
    iron_dunes_logic::stealth::mark_as_detected_by_ability(&mut list, &mut ctx, unit).unwrap();
    // The template to look like goes at once (`isDisguised` is false from
    // here), the tank's drawable stays until halfway.
    assert_eq!(look(&list), (None, true, true));
    assert_eq!(drawable(&list), Some(tank));
    // The reveal's new drawable stops the physics, as the disguise's did
    // (`resetDynamicPhysics` in both branches of `changeVisualDisguise`).
    // A yaw rate nothing else touches shows it.
    let yaw_rate = |list: &mut ObjectList| {
        list.objects[unit]
            .modules
            .iter_mut()
            .find_map(|m| match &mut m.state {
                ModuleState::Physics(physics) => Some(&mut physics.yaw_rate),
                _ => None,
            })
            .map(|rate| std::mem::replace(rate, 0.5))
            .unwrap()
    };
    yaw_rate(&mut list);
    for _ in 0..6 {
        step(&mut list, &mut ctx);
    }
    // At halfway the look has come off; at the end, the stealth too.
    assert_eq!(look(&list), (None, false, true));
    assert_eq!(list.objects[unit].status & disguised_bit, 0);
    assert_eq!(drawable(&list), None);
    assert_eq!(yaw_rate(&mut list), 0.0);
    for _ in 0..12 {
        step(&mut list, &mut ctx);
    }
    assert_eq!(look(&list), (None, false, false));
}

#[test]
fn a_chinook_told_to_combat_drop_flies_over_the_roof_and_a_rappeller_comes_down() {
    use iron_dunes_logic::ai::combat_drop::ai_rappel_into;
    use iron_dunes_logic::command_button::do_command_button_at_object;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, ChinookFlightStatus, CommandSource};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let set_position = iron_dunes_logic::object::set_position;
    let lifter = data.things.find_index(b"DropLifter").unwrap();
    let bunker = data.things.find_index(b"DropBunker").unwrap();
    let rappeller = data.things.find_index(b"Rappeller").unwrap();
    let chinook = new_object(&mut list, &mut ctx, lifter, mine, 0).unwrap();
    let neutral = ctx.players.players[0].default_team;
    let target = new_object(&mut list, &mut ctx, bunker, neutral, 0).unwrap();
    set_position(&mut list, &ctx, chinook, [100.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, target, [300.0, 200.0, 0.0]).unwrap();
    let frame = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        pathfind::process_pathfind_queue(list, ctx, 0).unwrap();
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    frame(&mut list, &mut ctx);
    assert_eq!(
        last_ai(&list.objects[chinook]).chinook,
        Some(ChinookFlightStatus::Flying)
    );
    let button = data.commands.find_button(b"Command_CombatDrop").unwrap();
    do_command_button_at_object(
        &mut list,
        &mut ctx,
        chinook,
        button,
        target,
        CommandSource::Script,
    )
    .unwrap();
    let state = |list: &ObjectList, o: usize| {
        last_ai(&list.objects[o])
            .machine
            .as_ref()
            .unwrap()
            .state
            .clone()
    };
    assert!(matches!(
        state(&list, chinook),
        AiStateId::ChinookMoveToBuilding(_)
    ));
    let mut highest: f32 = 0.0;
    for _ in 0..600 {
        frame(&mut list, &mut ctx);
        highest = highest.max(list.objects[chinook].position[2]);
        if !matches!(state(&list, chinook), AiStateId::ChinookMoveToBuilding(_)) {
            break;
        }
    }
    // Over the roof, near five above its twenty, rather than at its usual ten.
    let [x, _, z] = list.objects[chinook].position;
    assert!((x - 300.0).abs() < 20.0, "at {x}");
    assert!(highest > 20.0 && z > 20.0, "at {z}");
    // No art, no ropes: the drop ends at once, and it flies on.
    assert_eq!(state(&list, chinook), AiStateId::Idle);
    assert_eq!(
        last_ai(&list.objects[chinook]).chinook,
        Some(ChinookFlightStatus::Flying)
    );
    assert_eq!(list.objects[chinook].disabled_mask, 0);
    // A rappeller let down on its own comes to the ground at its pace.
    let unit = new_object(&mut list, &mut ctx, rappeller, mine, 0).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 100.0, 60.0]).unwrap();
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_rappel_into(
        &mut list,
        &mut ctx,
        unit,
        module,
        None,
        [100.0, 100.0, 0.0],
        CommandSource::Ai,
    )
    .unwrap();
    assert!(matches!(state(&list, unit), AiStateId::Rappel(_)));
    let mut frames = 0;
    while list.objects[unit].position[2] > 0.0 && frames < 300 {
        frame(&mut list, &mut ctx);
        frames += 1;
    }
    frame(&mut list, &mut ctx);
    assert_eq!(list.objects[unit].position[2], 0.0);
    assert!(frames > 2, "{frames}");
    assert_eq!(state(&list, unit), AiStateId::Idle);
}

#[test]
fn a_passenger_of_an_open_transport_shoots_from_inside_it() {
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let set_position = iron_dunes_logic::object::set_position;
    let bus = data.things.find_index(b"OpenBus").unwrap();
    let bunker = data.things.find_index(b"DropBunker").unwrap();
    let bus = new_object(&mut list, &mut ctx, bus, mine, 0).unwrap();
    let neutral = ctx.players.players[0].default_team;
    let target = new_object(&mut list, &mut ctx, bunker, neutral, 0).unwrap();
    set_position(&mut list, &ctx, bus, [100.0, 200.0, 0.0]).unwrap();
    // Straight ahead of where the rider sits, as it cannot turn.
    set_position(&mut list, &ctx, target, [150.0, 205.0, 0.0]).unwrap();
    let step = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    // The payload comes on the transport's first update.
    step(&mut list, &mut ctx);
    step(&mut list, &mut ctx);
    let rider = (0..list.objects.len())
        .find(|&o| list.objects[o].contained_by == Some(bus))
        .expect("a passenger");
    let module = list.objects[rider]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_attack_object_with_max_shots(
        &mut list,
        &mut ctx,
        rider,
        module,
        target,
        1,
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..90 {
        step(&mut list, &mut ctx);
    }
    assert_eq!(list.objects[rider].contained_by, Some(bus));
    assert!(iron_dunes_logic::body::health(&list.objects[target]) < 100.0);
}

#[test]
fn a_script_buys_a_science_its_player_can_afford() {
    use iron_dunes_map::script_templates::{action, condition};
    let buy = |science: &[u8]| {
        then(
            action::PLAYER_PURCHASE_SCIENCE,
            vec![name_parameter(b"Player_1"), name_parameter(science)],
        )
    };
    let has = |science: &[u8], flag: &[u8]| {
        script(
            flag,
            vec![when(
                condition::PLAYER_ACQUIRED_SCIENCE,
                vec![name_parameter(b"Player_1"), name_parameter(science)],
            )],
            vec![then(
                action::SET_FLAG,
                vec![name_parameter(flag), int_parameter(1)],
            )],
        )
    };
    let start = Script {
        is_one_shot: true,
        ..script(
            b"Start",
            vec![when(condition::CONDITION_TRUE, Vec::new())],
            vec![
                buy(b"SCIENCE_Dear"),
                buy(b"SCIENCE_Bought"),
                buy(b"SCIENCE_Nothing"),
            ],
        )
    };
    let scripts = ScriptList {
        scripts: vec![
            start,
            has(b"SCIENCE_Bought", b"Bought"),
            has(b"SCIENCE_Dear", b"Dear"),
        ],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        3,
        |players| players.players[1].science_purchase_points = 1,
        None,
        Some(scripts),
        |list, _, frame| {
            let engine = list.scripts.as_ref().unwrap();
            if frame >= 2 {
                // One point buys the cheap one; the dear one is out of reach.
                assert_eq!(engine.flag(b"Bought"), Some(true));
                assert_ne!(engine.flag(b"Dear"), Some(true));
            }
        },
    )
    .unwrap();
}

#[test]
fn a_garrisoned_rider_shoots_from_the_fire_point_nearest_its_victim() {
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
    use iron_dunes_logic::ai::moving::ai_enter;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let set_position = iron_dunes_logic::object::set_position;
    let house = data.things.find_index(b"CivilianHouse").unwrap();
    let grenadier = data.things.find_index(b"Grenadier").unwrap();
    let bunker = data.things.find_index(b"DropBunker").unwrap();
    let neutral = ctx.players.players[0].default_team;
    let building = new_object(&mut list, &mut ctx, house, neutral, 0).unwrap();
    let unit = new_object(&mut list, &mut ctx, grenadier, mine, 0).unwrap();
    let target = new_object(&mut list, &mut ctx, bunker, neutral, 0).unwrap();
    set_position(&mut list, &ctx, building, [200.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 200.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, target, [270.0, 200.0, 0.0]).unwrap();
    let step = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    step(&mut list, &mut ctx);
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_enter(
        &mut list,
        &mut ctx,
        unit,
        module,
        building,
        CommandSource::Script,
    )
    .unwrap();
    for _ in 0..600 {
        step(&mut list, &mut ctx);
        if list.objects[unit].contained_by.is_some() {
            break;
        }
    }
    assert_eq!(list.objects[unit].contained_by, Some(building));
    ai_attack_object_with_max_shots(
        &mut list,
        &mut ctx,
        unit,
        module,
        target,
        1,
        CommandSource::Script,
    )
    .unwrap();
    let at_point = |list: &ObjectList| {
        list.objects[building]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Garrison(g) => g.points.as_ref().map(|p| {
                    p.data
                        .iter()
                        .flatten()
                        .any(|d| d.object == list.objects[unit].id)
                }),
                _ => None,
            })
    };
    let mut seen_at_point = false;
    for _ in 0..120 {
        step(&mut list, &mut ctx);
        seen_at_point |= at_point(&list) == Some(true);
        if iron_dunes_logic::body::health(&list.objects[target]) < 100.0 {
            break;
        }
    }
    // It took a fire point to shoot from, and hit, without leaving.
    assert!(seen_at_point);
    assert!(iron_dunes_logic::body::health(&list.objects[target]) < 100.0);
    assert_eq!(list.objects[unit].contained_by, Some(building));
}

#[test]
fn a_unit_told_to_face_a_place_turns_to_it_and_goes_idle() {
    use iron_dunes_logic::ai::face::ai_face_command;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let grenadier = data.things.find_index(b"Grenadier").unwrap();
    let unit = new_object(&mut list, &mut ctx, grenadier, mine, 0).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, unit, [100.0, 100.0, 0.0]).unwrap();
    let step = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    step(&mut list, &mut ctx);
    let module = list.objects[unit]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    assert_eq!(list.objects[unit].orientation, 0.0);
    ai_face_command(
        &mut list,
        &mut ctx,
        unit,
        module,
        None,
        [100.0, 200.0, 0.0],
        CommandSource::Script,
    )
    .unwrap();
    let state = |list: &ObjectList| {
        last_ai(&list.objects[unit])
            .machine
            .as_ref()
            .unwrap()
            .state
            .clone()
    };
    assert!(matches!(state(&list), AiStateId::Face { .. }));
    for _ in 0..90 {
        step(&mut list, &mut ctx);
    }
    // Facing up the map, within about two degrees, and done.
    let angle = list.objects[unit].orientation;
    assert!(
        (angle - std::f32::consts::FRAC_PI_2).abs() < 0.035,
        "{angle}"
    );
    assert_eq!(list.objects[unit].position[0], 100.0);
    assert_eq!(state(&list), AiStateId::Idle);
}

#[test]
fn a_script_launches_the_rocket_and_the_pad_opens() {
    use iron_dunes_logic::command_button::do_command_button;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::pathfind;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let mut list = ObjectList::default();
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 1000,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let pad = data.things.find_index(b"RocketPad").unwrap();
    let pad = new_object(&mut list, &mut ctx, pad, player, 0).unwrap();
    let button = data.commands.find_button(b"Command_LaunchRocket").unwrap();
    let opening = 1u128
        << iron_dunes_data::module::MODEL_CONDITION_NAMES
            .iter()
            .position(|&n| n == "DOOR_1_OPENING")
            .unwrap();
    let ready = |list: &ObjectList| {
        list.objects[pad]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::SpecialPower(timer) => Some(timer.available_on_frame),
                _ => None,
            })
            .unwrap()
    };
    ctx.frame = 10;
    // Disabled, it does nothing.
    list.objects[pad].disabled_mask = 1;
    do_command_button(&mut list, &mut ctx, pad, button, CommandSource::Script).unwrap();
    assert_eq!(list.objects[pad].module_conditions & opening, 0);
    list.objects[pad].disabled_mask = 0;
    do_command_button(&mut list, &mut ctx, pad, button, CommandSource::Script).unwrap();
    // The door opens and the power recharges from now: a second.
    assert_ne!(list.objects[pad].module_conditions & opening, 0);
    assert_eq!(ready(&list), 40);
}

#[test]
fn a_unit_told_to_move_while_out_of_the_way_finishes_that_first() {
    use iron_dunes_logic::ai::moving::{ai_move_away_from_unit, ai_move_to_position};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::{AiState, AiStateId, CommandSource, ModuleState};
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let walker = data.things.find_index(b"Walker").unwrap();
    let mover = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    let ally = new_object(&mut list, &mut ctx, walker, player, 0).unwrap();
    list.objects[mover].position = [55.0, 205.0, 0.0];
    list.objects[ally].position = [205.0, 205.0, 0.0];
    let module = pathfind::ai_module(&list, mover).unwrap();
    let ai_of = |list: &ObjectList, at: usize| -> AiState {
        match &list.objects[at].modules[module].state {
            ModuleState::Ai(ai) => ai.as_ref().clone(),
            _ => unreachable!(),
        }
    };

    // The mover's path runs along a row of cells, past the ally.
    ai_move_to_position(
        &mut list,
        &mut ctx,
        mover,
        module,
        [355.0, 205.0, 0.0],
        CommandSource::Ai,
    )
    .unwrap();
    for _ in 0..2 {
        let err = update_objects(&mut list, &mut ctx);
        assert!(err.is_ok(), "{err:?}");
    }
    assert!(ai_of(&list, mover).path.is_some());
    let mover_id = list.objects[mover].id;

    // Without a path, the unit only notes who it moved from.
    let ally_id = list.objects[ally].id;
    ai_move_away_from_unit(&mut list, &mut ctx, mover, module, ally).unwrap();
    let state = ai_of(&list, mover);
    assert_eq!(state.move_out_of_way[0], ally_id);
    assert!(state.machine.unwrap().temporary.is_none());

    // The ally moves out of the way, in the temporary state.
    ai_move_away_from_unit(&mut list, &mut ctx, ally, module, mover).unwrap();
    let state = ai_of(&list, ally);
    let machine = state.machine.as_ref().unwrap();
    let temporary = machine.temporary.as_ref().expect("a temporary state");
    assert_eq!(temporary.frame_end, ctx.frame + 300);
    assert!(temporary.move_to.waiting_for_path);
    assert_eq!(state.move_out_of_way[0], mover_id);
    assert!(state.is_idle() && !state.is_moving());
    assert!(!state.waiting_for_path);
    let path = state.path.as_ref().expect("a path");
    let end = path.nodes[path.last().unwrap()].position;
    let frame_end = temporary.frame_end;

    // Told to move, its machine clears, but the move out of the way stays,
    // as in the original, and updates in place of the new move until it
    // runs out of time.
    ai_move_to_position(
        &mut list,
        &mut ctx,
        ally,
        module,
        [205.0, 355.0, 0.0],
        CommandSource::Script,
    )
    .unwrap();
    let state = ai_of(&list, ally);
    let machine = state.machine.as_ref().unwrap();
    let temporary = machine.temporary.as_ref().expect("a temporary state");
    assert_eq!(temporary.frame_end, frame_end);
    assert_eq!(temporary.move_to.goal_position, end);
    let AiStateId::MoveTo(move_to) = &machine.state else {
        panic!("not moving: {:?}", machine.state);
    };
    assert_eq!(move_to.goal_position, [205.0, 355.0, 0.0]);
    while ai_of(&list, ally).machine.unwrap().temporary.is_some() {
        let err = update_objects(&mut list, &mut ctx);
        assert!(err.is_ok(), "{err:?}");
        assert!(ctx.frame <= frame_end + 2, "still moving out of the way");
    }
    // Its path goes as the move out of the way ends; the new move, with
    // none and no longer waiting for one, fails as the original's does,
    // and the unit idles.
    let state = ai_of(&list, ally);
    assert!(state.path.is_none());
    assert_eq!(state.machine.unwrap().state, AiStateId::Idle);
}

#[test]
fn a_group_told_to_attack_a_unit_attacks_it_but_the_held_do_not() {
    use iron_dunes_logic::ai::group::group_attack_object;
    use iron_dunes_logic::module::{AiStateId, CommandSource};
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let spotter = data.things.find_index(b"Spotter").unwrap();
    let near = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let far = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let held = new_object(&mut list, &mut ctx, spotter, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, near, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, far, [60.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, held, [80.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [140.0, 100.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    // DISABLED_HELD.
    list.objects[held].disabled_mask |= 1 << 3;
    group_attack_object(
        &mut list,
        &mut ctx,
        &[far, held, near],
        enemy,
        -1,
        CommandSource::Script,
    )
    .unwrap();
    let goal = |list: &ObjectList, at: usize| match &last_ai(&list.objects[at])
        .machine
        .as_ref()
        .unwrap()
        .state
    {
        AiStateId::Attack(attack) => Some(attack.goal),
        _ => None,
    };
    let id = list.objects[enemy].id;
    assert_eq!(goal(&list, near), Some(id));
    assert_eq!(goal(&list, far), Some(id));
    assert_eq!(goal(&list, held), None);
}

#[test]
fn a_weapon_that_kills_its_firer_kills_it() {
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    let health = iron_dunes_logic::body::health;
    let mut pairs = Vec::new();
    for (name, y) in [(&b"Bomber"[..], 105.0), (&b"Shooter"[..], 305.0)] {
        let thing = data.things.find_index(name).unwrap();
        let firer = new_object(&mut list, &mut ctx, thing, mine, 0).unwrap();
        let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
        set_position(&mut list, &ctx, firer, [105.0, y, 0.0]).unwrap();
        // Straight ahead, as it cannot turn, at the middle of a cell.
        set_position(&mut list, &ctx, enemy, [125.0, y, 0.0]).unwrap();
        pairs.push((firer, enemy));
    }
    partition::update(&mut list, &mut ctx).unwrap();
    for &(firer, enemy) in &pairs {
        let module = list.objects[firer]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
            .unwrap();
        ai_attack_object_with_max_shots(
            &mut list,
            &mut ctx,
            firer,
            module,
            enemy,
            1,
            CommandSource::Script,
        )
        .unwrap();
    }
    for _ in 0..30 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    // With a radius, the firer dies among those it hurts; without, it dies
    // instead of hurting its victim.
    let [(bomber, blasted), (shooter, spared)] = pairs[..] else {
        unreachable!()
    };
    assert!(list.objects[bomber].effectively_dead);
    assert_eq!(health(&list.objects[blasted]), 90.0);
    assert!(list.objects[shooter].effectively_dead);
    assert_eq!(health(&list.objects[spared]), 100.0);
}

#[test]
fn subdual_damage_disables_a_unit_until_it_heals_away() {
    use iron_dunes_logic::body::{attempt_damage, health, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::pathfind;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let mut list = ObjectList::default();
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 1000,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let thing = data.things.find_index(b"Subduable").unwrap();
    let made = new_object(&mut list, &mut ctx, thing, player, 0).unwrap();
    let subdual = iron_dunes_data::armor::DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == "SUBDUAL_MISSILE")
        .unwrap();
    let subdued = |list: &ObjectList| list.objects[made].disabled_mask & 1 << 10 != 0;
    let damage = |list: &ObjectList| {
        let o = &list.objects[made];
        match &o.modules[o.body.unwrap()].state {
            ModuleState::ActiveBody(body) => body.current_subdual_damage,
            _ => unreachable!(),
        }
    };
    let info = DamageInfo {
        damage_type: subdual,
        death_type: 0,
        source: None,
        amount: 120.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, made, &info).unwrap();
    // Its health is untouched; past its greatest health, it is subdued.
    assert_eq!(health(&list.objects[made]), 100.0);
    assert_eq!(damage(&list), 120.0);
    assert!(subdued(&list));
    attempt_damage(&mut list, &mut ctx, made, &info).unwrap();
    assert_eq!(damage(&list), 150.0);
    // Every third update, 50 heals away; at 100 it is still subdued,
    // below, free again.
    let mut seen = Vec::new();
    for _ in 0..12 {
        update_objects(&mut list, &mut ctx).unwrap();
        seen.push((damage(&list), subdued(&list)));
    }
    assert_eq!(
        seen,
        [
            (150.0, true),
            (150.0, true),
            (150.0, true),
            (100.0, true),
            (100.0, true),
            (100.0, true),
            (50.0, false),
            (50.0, false),
            (50.0, false),
            (0.0, false),
            (0.0, false),
            (0.0, false),
        ]
    );
    assert_eq!(health(&list.objects[made]), 100.0);
}

#[test]
fn an_aircraft_heads_straight_for_a_place_in_range_of_its_victim() {
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let gunship = data.things.find_index(b"Gunship").unwrap();
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let flier = new_object(&mut list, &mut ctx, gunship, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, flier, [55.0, 205.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [305.0, 205.0, 0.0]).unwrap();
    // It lifts off first.
    for _ in 0..10 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert!(list.objects[flier].position[2] > 1.0);
    let module = list.objects[flier]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_attack_object_with_max_shots(
        &mut list,
        &mut ctx,
        flier,
        module,
        enemy,
        1,
        CommandSource::Script,
    )
    .unwrap();
    let mut path = None;
    for _ in 0..10 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        if let Some(p) = &last_ai(&list.objects[flier]).path {
            path = Some(p.clone());
            break;
        }
    }
    // Two nodes, straight from where it is (at the goal's height) to a
    // free cell in the rifle's range of the victim, short of it.
    let path = path.expect("a path");
    let first = path.first().unwrap();
    let last = path.last().unwrap();
    assert_eq!(path.nodes[first].next, Some(last));
    assert_eq!(path.nodes[first].next_optimized, Some(last));
    let goal = path.nodes[last].position;
    let enemy_at = list.objects[enemy].position;
    let (dx, dy) = (goal[0] - enemy_at[0], goal[1] - enemy_at[1]);
    let dist = (dx * dx + dy * dy).sqrt();
    assert!(goal[0] < enemy_at[0], "{goal:?}");
    assert!(dist > 50.0 && dist < 100.0, "{goal:?} at {dist}");
    // It flies there.
    let start = list.objects[flier].position[0];
    for _ in 0..30 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert!(list.objects[flier].position[0] > start + 10.0);
}

#[test]
fn an_aircraft_too_close_for_its_weapon_goes_on_past_its_victim() {
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let gunship = data.things.find_index(b"LongGunship").unwrap();
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let flier = new_object(&mut list, &mut ctx, gunship, mine, 0).unwrap();
    let enemy = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, flier, [55.0, 205.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, enemy, [75.0, 205.0, 0.0]).unwrap();
    // It lifts off first.
    for _ in 0..10 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert!(list.objects[flier].position[2] > 1.0);
    let module = list.objects[flier]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_attack_object_with_max_shots(
        &mut list,
        &mut ctx,
        flier,
        module,
        enemy,
        1,
        CommandSource::Script,
    )
    .unwrap();
    let mut path = None;
    for _ in 0..10 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        if let Some(p) = &last_ai(&list.objects[flier]).path {
            path = Some(p.clone());
            break;
        }
    }
    // Inside the weapon's minimum range, ahead of it: it goes on past the
    // victim, halfway between the ranges (and the bounding circles) out,
    // the way it faces.
    let path = path.expect("a path");
    let first = path.first().unwrap();
    let last = path.last().unwrap();
    assert_eq!(path.nodes[first].next_optimized, Some(last));
    let goal = path.nodes[last].position;
    let enemy_at = list.objects[enemy].position;
    // 67.5 between the ranges (both a quarter cell short, as
    // `getAttackRange` and `getMinimumAttackRange` rationalize them), 5
    // for its own circle, and the victim's.
    let out = goal[0] - enemy_at[0];
    assert!((72.5..78.75).contains(&out), "{goal:?}");
    assert_eq!(goal[1], enemy_at[1]);
}

#[test]
fn a_subdued_missile_is_jammed_and_loses_its_victim() {
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
    use iron_dunes_logic::body::{attempt_damage, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let tank = data.things.find_index(b"JammableMissileTank").unwrap();
    let target = data.things.find_index(b"ShellTarget").unwrap();
    let missile = data.things.find_index(b"JammableMissile").unwrap();
    let shooter = new_object(&mut list, &mut ctx, tank, mine, 0).unwrap();
    let victim = new_object(&mut list, &mut ctx, target, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [105.0, 205.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, victim, [185.0, 205.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let module = list.objects[shooter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    ai_attack_object_with_max_shots(
        &mut list,
        &mut ctx,
        shooter,
        module,
        victim,
        1,
        CommandSource::Script,
    )
    .unwrap();
    let mut fired = None;
    for _ in 0..30 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        fired = (0..list.objects.len()).find(|&o| list.objects[o].template == missile);
        if fired.is_some() {
            break;
        }
    }
    let fired = fired.expect("a missile");
    let jammed = 1u128
        << iron_dunes_data::module::MODEL_CONDITION_NAMES
            .iter()
            .position(|&n| n == "JAMMED")
            .unwrap();
    let subdual = iron_dunes_data::armor::DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == "SUBDUAL_MISSILE")
        .unwrap();
    let info = DamageInfo {
        damage_type: subdual,
        death_type: 0,
        source: None,
        amount: 150.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, fired, &info).unwrap();
    // Subdued, it shows it, and no longer heads for its victim, but for a
    // place scattered from it.
    let o = &list.objects[fired];
    assert_ne!(o.module_conditions & jammed, 0);
    let ai = last_ai(o);
    let machine = ai.machine.as_ref().unwrap();
    assert_eq!(machine.goal_object, 0);
    let goal = machine.goal_position;
    assert_ne!(goal, list.objects[victim].position);
    assert!((goal[0] - 185.0).abs() <= 75.0 && (goal[1] - 205.0).abs() <= 75.0);
    assert_eq!(goal[0].fract(), 0.0);
    assert_eq!(goal[1].fract(), 0.0);
}

#[test]
fn enough_blows_close_together_set_off_a_historic_bonus_weapon() {
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
    use iron_dunes_logic::body::health;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::CommandSource;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    data.global_data.historic_damage_limit = 60;
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let tank = data.things.find_index(b"PounderTank").unwrap();
    let target = data.things.find_index(b"ShellTarget").unwrap();
    let shooter = new_object(&mut list, &mut ctx, tank, mine, 0).unwrap();
    let victim = new_object(&mut list, &mut ctx, target, theirs, 0).unwrap();
    let set_position = iron_dunes_logic::object::set_position;
    set_position(&mut list, &ctx, shooter, [105.0, 205.0, 0.0]).unwrap();
    // Straight ahead, as it cannot turn.
    set_position(&mut list, &ctx, victim, [145.0, 205.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    let module = list.objects[shooter]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap();
    // Before the limit's frames have passed, the unsigned expiry would
    // forget every blow at once.
    for _ in 0..100 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    let mut seen = Vec::new();
    for shots in [2, 1] {
        ai_attack_object_with_max_shots(
            &mut list,
            &mut ctx,
            shooter,
            module,
            victim,
            shots,
            CommandSource::Script,
        )
        .unwrap();
        for _ in 0..20 {
            partition::update(&mut list, &mut ctx).unwrap();
            update_objects(&mut list, &mut ctx).unwrap();
        }
        seen.push(health(&list.objects[victim]));
    }
    // Two blows, then the third within the bonus time and radius sets off
    // the firestorm.
    assert_eq!(seen, [98.0, 47.0]);
}

#[test]
fn a_wanderer_standing_still_sets_off_somewhere_near() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::AiStateId;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let _ = theirs;
    let wanderer = data.things.find_index(b"Wanderer").unwrap();
    let made = new_object(&mut list, &mut ctx, wanderer, mine, 0).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, made, [105.0, 105.0, 0.0]).unwrap();
    let state = |list: &ObjectList| {
        last_ai(&list.objects[made])
            .machine
            .as_ref()
            .unwrap()
            .state
            .clone()
    };
    assert_eq!(state(&list), AiStateId::Idle);
    for _ in 0..2 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    // On its first update, it heads 5 to 50 off on each axis (its goal
    // then adjusted to a cell).
    let AiStateId::MoveTo(move_to) = state(&list) else {
        panic!("not moving: {:?}", state(&list));
    };
    for axis in 0..2 {
        let off = move_to.goal_position[axis] - 105.0;
        assert!((0.0..=60.0).contains(&off), "{off}");
    }
}

#[test]
fn a_dying_helicopter_spirals_down_and_leaves_its_rubble() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let _ = theirs;
    let copter = data.things.find_index(b"CrashingCopter").unwrap();
    let rubble = data.things.find_index(b"CopterRubble").unwrap();
    let flier = new_object(&mut list, &mut ctx, copter, mine, 0).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, flier, [205.0, 205.0, 0.0]).unwrap();
    for _ in 0..10 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert!(list.objects[flier].position[2] > 1.0);
    let info = iron_dunes_logic::body::DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    };
    iron_dunes_logic::body::attempt_damage(&mut list, &mut ctx, flier, &info).unwrap();
    assert!(list.objects[flier].effectively_dead);
    let start = list.objects[flier].orientation;
    let held = 1 << iron_dunes_data::module::DISABLED_HELD;
    let mut landed = None;
    for frame in 0..300 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        if !list.is_live(flier) {
            break;
        }
        if landed.is_none() && list.objects[flier].disabled_mask & held != 0 {
            landed = Some(frame);
        }
    }
    // It spun and drifted on its way down, was held on landing, and a few
    // frames later was destroyed, its rubble left behind.
    let landed = landed.expect("it landed");
    assert!(landed > 0, "{landed}");
    assert!(!list.is_live(flier));
    let rubble = list
        .objects
        .iter()
        .position(|o| o.template == rubble)
        .expect("rubble");
    assert_ne!(list.objects[rubble].orientation, start);
    let [x, y, _] = list.objects[rubble].position;
    assert!((x - 205.0).abs() + (y - 205.0).abs() > 1.0, "{x} {y}");
}

#[test]
fn a_hive_passes_its_damage_to_the_slave_nearest_the_shooter() {
    use iron_dunes_logic::body::{attempt_damage, health, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let _ = theirs;
    let hive = data.things.find_index(b"HiveSite").unwrap();
    let walker = data.things.find_index(b"Walker").unwrap();
    let hive = new_object(&mut list, &mut ctx, hive, mine, 0).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, hive, [105.0, 105.0, 0.0]).unwrap();
    let shooter = new_object(&mut list, &mut ctx, walker, theirs, 0).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, shooter, [205.0, 105.0, 0.0]).unwrap();
    for _ in 0..3 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    let drone = data.things.find_index(b"HiveDrone").unwrap();
    let drone = list
        .objects
        .iter()
        .position(|o| o.template == drone)
        .expect("a slave");
    let explosion = iron_dunes_data::armor::DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == "EXPLOSION")
        .unwrap();
    let blow = |amount, source| DamageInfo {
        damage_type: explosion,
        death_type: 0,
        source,
        amount,
        kill: false,
        status_type: 0,
    };
    // With a slave, the slave takes it.
    attempt_damage(&mut list, &mut ctx, hive, &blow(10.0, Some(shooter))).unwrap();
    assert_eq!(health(&list.objects[hive]), 100.0);
    assert_eq!(health(&list.objects[drone]), 40.0);
    // With no shooter, the hive does.
    attempt_damage(&mut list, &mut ctx, hive, &blow(10.0, None)).unwrap();
    assert_eq!(health(&list.objects[hive]), 90.0);
    // With no slave left, it is swallowed.
    attempt_damage(&mut list, &mut ctx, hive, &blow(1000.0, Some(shooter))).unwrap();
    assert!(list.objects[drone].effectively_dead);
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    attempt_damage(&mut list, &mut ctx, hive, &blow(10.0, Some(shooter))).unwrap();
    assert_eq!(health(&list.objects[hive]), 90.0);
}

#[test]
fn a_dying_building_leaves_a_hole_that_heals_while_it_waits() {
    use iron_dunes_logic::body::{attempt_damage, health, max_health, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let _ = theirs;
    let shack = data.things.find_index(b"RebuildableShack").unwrap();
    let hole = data.things.find_index(b"ShackHole").unwrap();
    let shack = new_object(&mut list, &mut ctx, shack, mine, 0).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, shack, [105.0, 105.0, 0.0]).unwrap();
    iron_dunes_logic::object::set_orientation(&mut list, &ctx, shack, 1.0).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let blow = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, shack, &blow).unwrap();
    // The hole stands where it stood, as big, its health as made but its
    // greatest the data's.
    let hole = list
        .objects
        .iter()
        .position(|o| o.template == hole)
        .expect("a hole");
    let h = &list.objects[hole];
    assert_eq!(h.position[..2], [105.0, 105.0]);
    assert_eq!(h.orientation, 1.0);
    assert_eq!(h.geometry.major_radius, 15.0);
    assert_eq!(h.geometry.minor_radius, 12.0);
    assert_eq!(max_health(h), 50.0);
    assert_eq!(health(h), 10.0);
    // It heals 30% of its greatest health a second while it waits a
    // second for its worker.
    for _ in 0..10 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert!(
        (health(&list.objects[hole]) - 15.0).abs() < 0.01,
        "{}",
        health(&list.objects[hole])
    );
}

#[test]
fn a_battle_bus_lives_again_as_a_hulk_until_left_empty() {
    use iron_dunes_logic::body::{attempt_damage, health, max_health, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let _ = theirs;
    let bus = data.things.find_index(b"UndeadBus").unwrap();
    let rider = data.things.find_index(b"BusRider").unwrap();
    let bus = new_object(&mut list, &mut ctx, bus, mine, 0).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, bus, [105.0, 105.0, 0.0]).unwrap();
    for _ in 0..3 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    let rider = list
        .objects
        .iter()
        .position(|o| o.template == rider)
        .expect("a rider");
    let blow = |amount| DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount,
        kill: false,
        status_type: 0,
    };
    // A killing blow leaves it alive on its second life, its rider hurt.
    attempt_damage(&mut list, &mut ctx, bus, &blow(1000.0)).unwrap();
    let b = &list.objects[bus];
    assert!(!b.effectively_dead);
    assert_eq!(max_health(b), 50.0);
    assert_eq!(health(b), 50.0);
    assert_eq!(health(&list.objects[rider]), 50.0);
    // It is thrown up, then lands held.
    let held = 1 << iron_dunes_data::module::DISABLED_HELD;
    let mut highest: f32 = 0.0;
    for _ in 0..60 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        highest = highest.max(list.objects[bus].position[2]);
    }
    assert!(highest > 1.0, "{highest}");
    assert_ne!(list.objects[bus].disabled_mask & held, 0);
    assert!(!list.objects[bus].effectively_dead);
    // Left empty, it dies a while later.
    attempt_damage(&mut list, &mut ctx, rider, &blow(1000.0)).unwrap();
    let mut died = None;
    for frame in 0..120 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        if list.objects[bus].effectively_dead {
            died = Some(frame);
            break;
        }
    }
    let died = died.expect("it died");
    assert!(died >= 30, "{died}");
}

#[test]
fn completing_a_structure_clears_friendly_mines_under_it() {
    use iron_dunes_logic::object::{
        finish_structure_construction, set_position, CONSTRUCTION_COMPLETE,
        OBJECT_STATUS_DESTROYED, OBJECT_STATUS_UNDER_CONSTRUCTION,
    };
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let depot = data.things.find_index(b"Depot").unwrap();
    let mine = data.things.find_index(b"ClearableMine").unwrap();
    let player = players.players[1].default_team.unwrap();
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, None);
    let mut random = Random::new(0);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let structure = new_object(
        &mut list,
        &mut ctx,
        depot,
        Some(player),
        OBJECT_STATUS_UNDER_CONSTRUCTION,
    )
    .unwrap();
    let mine = new_object(&mut list, &mut ctx, mine, Some(player), 0).unwrap();
    set_position(&mut list, &ctx, structure, [0.5, 0.5, 0.0]).unwrap();
    set_position(&mut list, &ctx, mine, [0.5, 0.5, 0.0]).unwrap();
    iron_dunes_logic::partition::update(&mut list, &mut ctx).unwrap();

    finish_structure_construction(&mut list, &mut ctx, structure).unwrap();

    assert_ne!(list.objects[mine].status & OBJECT_STATUS_DESTROYED, 0);
    assert_eq!(
        list.objects[structure].construction_percent,
        CONSTRUCTION_COMPLETE
    );
    assert_eq!(
        list.objects[structure].status & OBJECT_STATUS_UNDER_CONSTRUCTION,
        0
    );
}
