//! The INI every object test loads: weapons, sciences, player templates and
//! the test objects, each with only the modules its tests need.

pub(crate) const OBJECTS: &str = "\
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
