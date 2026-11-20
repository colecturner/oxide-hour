# INI block parsing

How each INI block type is parsed: field rules, defaults, inheritance and the
quirks retail has.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

## Findings on INI block parsing

Sources: `INI.cpp` (`theTypeTable`, `initFromINI`, field parsers),
`NameKeyGenerator.cpp`, the block parsers named below and the files they
use, from both pinned trees; see `reference/game_data.json` and
`reference/name_key.json`. Ported so far: every CRC-tracked file from the
first retail checkpoint through `Armor` (`Science`, `Multiplayer` with
`OnlineChatColors`, `Terrain`, `Roads`, `Rank`, `PlayerTemplate`,
`FXList`, `Weapon`, `ObjectCreationList`, `Locomotor`, `SpecialPower`,
`DamageFX` and `Armor`): every block type before the Object directory.
`Object` and `ObjectReskin` are ported with the data of the module types
`Default\Object.ini` uses, every body, every die module, every W3D
draw module, every AI update, `PhysicsBehavior`, every upgrade and every
container.

1. Tokens come from `strtok` on the current line, so the separator ending a
   token is consumed and each call may use different separators (default
   `" \n\r\t="`, plus '%', ':' or a quote-oriented set). Block type and
   field names match case-sensitively; `End` matches in any case and the
   rest of its line is ignored. Blank lines are skipped. An unknown block or
   field is `INI_UNKNOWN_TOKEN`, a missing or unscannable value
   `INI_INVALID_DATA`, and end of file inside a block `INI_MISSING_END_TOKEN`.
   Block types the original knows but the port lacks are reported as not
   ported, never skipped.
2. Numbers use `sscanf`: `%d` and `%u` take a sign and wrap, trailing text
   is ignored, and `%f` takes the longest valid prefix. `scanPercentToReal`
   divides by 100 in single precision (`setFPMode` sets the x87 unit to
   24-bit precision). MSVC's `%f` converts through an 80-bit intermediate
   while Rust rounds correctly, so a value within about 2^-40 of an `f32`
   rounding boundary could differ; no stock value is known to. The
   community tree parses with `std::from_chars` when built as C++17; the
   oracle builds its `sscanf` path, which is the retail one.
   An exponent marker without digits (`2e`) is read as `2` by the port;
   glibc's `sscanf` rejects it, as the C standard requires, and MSVC's
   behavior is unverified. Neither appears in stock data.
   `getNextAsciiString` takes one token, or for a token starting with '"'
   the text up to the next '"', joining the two halves with a space only
   when the second is longer than one character (`"a b"` gives `ab`).
3. `NameKeyGenerator` hands out keys 1, 2, 3, ... in order of first use, so
   key values depend on load order. `nameToLowercaseKey` hashes the
   lowercased name but stores and matches differently from `nameToKey`;
   mixing them is reproduced exactly. The community tree asserts retail
   values of `m_nextID`: 1 before Science loads and 2,265 after the Object
   directory. The port matches the first; the second needs every block in
   between.
4. `Science`: the name is keyed first; a second definition of a name is
   `INI_INVALID_DATA`. The original adds the entry before reading fields
   with an invalid id, so a science cannot list itself as a prerequisite.
   Prerequisite names are keyed (allocating a key) before the existence
   check. `None` in a science list clears it and stops. Root sciences are
   computed after parsing.
5. `Rank`: ranks must be defined in order starting at 1.
   `SciencePurchasePointsGranted` is read with `%u` into a signed field.
6. `Armor`: coefficients are percentages; `Default` sets all 38 damage
   types; redefining an armor starts from 100% for every type. EA's field
   table lacks its terminator and an unknown damage type writes before the
   array (both undefined behavior); the community tree fixes both, and the
   port treats them as errors as the community tree does.
7. `Multiplayer.ini`: `MultiplayerColor` looks for an existing color whose
   tooltip (not block name) equals the block name, so stock blocks always
   add colors; the packed color is `getAsInt` of the parsed components,
   exact for every 0-255 value. Only the last `Default` starting money
   choice counts (more asserts in debug builds). None of these blocks reads
   the load type. `OnlineChatColors` uses Zero Hour's defaults.
8. `Terrain`: a redefinition continues from the existing type (stock
   Terrain.ini redefines some names); a new type copies `DefaultTerrain`.
9. `Road` and `Bridge`: defining the same road, or the same bridge, twice is
   `INI_INVALID_DATA`; a road and a bridge may share a name. Roads and
   bridges share one id counter starting at 1. New roads copy texture and
   widths from `DefaultRoad`; new bridges copy texture, scale, models,
   damage textures, effect height and effect count from `DefaultBridge`.
   The original's loop meant to copy sounds and effects copies the new
   bridge's own empty values, so those are never inherited. `DamagedToSound`
   and `RepairedToSound` both store the `DAMAGED` state only.
10. `PlayerTemplate`: the name is keyed, then looked up with
    `findPlayerTemplate`, whose first call keys 15 names in function-local
    statics (`FactionAmerica`, four American general aliases, then the same
    for China and GLA). On stock data that call is during the first block,
    so those keys follow `FactionCivilian`'s. The lookup resolves a
    general's alias to its faction: such a block continues the faction's
    template and then gives it the alias's key, after which the faction's
    own name no longer finds it. Stock data uses no alias names.
    Production cost, time and veterancy entries key the unit name before
    reading the value. `StartMoney` is an `Int` stored unsigned; EA's
    `deposit` also queues the deposit sound during loading, which the
    community tree does not.
11. `FXList`: the name is keyed and the list created and cleared before its
    effects are read, so a redefinition starts over (stock FXList.ini
    defines two names twice), a list can refer to itself, and a failed
    parse leaves the effects read so far. Each effect is added only after
    its own `End`. `FXListAtBonePos`'s `FX` looks the list up at once:
    `None` (any case) keys nothing; any other name is keyed, and a list not
    yet defined is stored as null even if defined later. Both trees parse
    identically. `ParticleSystem`'s `Ricochet` has no constructor default;
    pool blocks are zeroed, so it starts false.
12. `Weapon`: the name is keyed and a new weapon added before its fields are
    read, so it can name itself as `HistoricBonusWeapon` and a failed parse
    leaves it partly read. Defining a weapon again outside a map override
    returns at once in retail builds, so the second block's lines are read
    as block types (and fail as unknown). `HistoricBonusWeapon`, `FireFX`
    and the other FX fields look up at once like `FXListAtBonePos`;
    object, OCL and particle system names are kept as written (the
    original looks particle systems up at once, in `ParticleSystem.ini`,
    which loads earlier outside the CRC and keys nothing).
    `ProjectileObject = None` (any case) is cleared after the block.
    `FireSound = NoSound` leaves any earlier sound in place.
    `DelayBetweenShots` is `<msec>` or `Min:<msec> Max:<msec>`, any token
    but `Max` after the minimum repeating it; both are rounded up to frames
    and stored as `Int`. EA reads a missing token there as a null pointer
    and crashes; the community tree and the port report invalid data.
    `WeaponBonus` creates the bonus set (all 100%) before reading its line,
    whose percent is split at the default separators. Both trees parse
    identically otherwise.
13. `ObjectCreationList`: keyed, created and cleared before reading like
    `FXList` (stock data defines one name twice). Each nugget is added after
    its own `End`. `CreateObject` and `CreateDebris` share a common field
    table, searched before their own (`initFromINIMulti`: the first table
    with the field wins); `DeliverPayload` searches its own table, then
    `DeliverPayloadData`'s. `DeliveryDecal` reads a nested radius decal
    block with its own `End`. `ObjectNames` and `ModelNames` read a second
    token inside the loop as well as in its step, so retail keeps only every
    other name: 74 stock ten-model lists keep five each. The community tree
    keeps this under `RETAIL_COMPATIBLE_CRC`. `Payload = <name> [count]`
    counts 1 without a count. `Mass` must be above zero. EA's debris
    disposition names lack their terminator (an unknown name reads past
    them); the port reports invalid data as the community tree does.
    `MinLODRequired` takes EA's `Low`, `Medium`, `High` or `Custom`; the
    community tree adds `VeryHigh` before `Custom`. Weapon and FX lookups key
    names as before; object, model and particle system names are kept.
14. `Locomotor`: the name is keyed, and a new template is stored only when
    its block and `validate` both succeed. Defining a name again reads the
    new block over the stored template in place, so fields read before an
    error stay changed and damaged values that `validate` already filled
    in keep their first values. `validate` copies any damaged speed, turn
    rate, acceleration or lift left out of the block from its undamaged
    value. It raises `WINGS` minimum speeds and `THRUST` speeds that are
    zero or less to 0.01. A `THRUST` locomotor with a `ZAxisBehavior` or
    lift is `INI_INVALID_DATA`. Accelerations are per second squared times
    `(1 / 30) * (1 / 30)`, the factor squared first; `Extra2DFriction` is
    per second times `1 / 30`. The community tree adds a speed scale
    derived after loading (not read from INI), and Generals-only code; it
    parses Zero Hour identically.
15. `SpecialPower`: names are not keyed; templates are found by exact,
    case-sensitive name in definition order. Defining a name again is
    `INI_INVALID_DATA` before its block is read. A new template copies
    `DefaultSpecialPower` (from `Default\SpecialPower.ini`) when that
    exists, then takes its own name and the next ID, counting from 1, and
    is stored before its block is read, so a failed block keeps it with the
    fields read so far. `RequiredScience` keys its name before checking it
    exists, as `PlayerTemplate` sciences do. `DetectionTime` defaults to
    300 frames, and `AcademyClassify` to `ACT_NONE` because memory pools
    hand out zeroed blocks. `ALLOW_DEMORALIZE` is not defined, so `Enum`
    accepts `SPECIAL_DEMORALIZE_OBSOLETE`. Both trees parse identically.
16. `DamageFX`: the name is keyed and its entry created or cleared before
    the block is read, so a failed block keeps the lines read so far, and
    map overrides take the same path. Each field names a damage type, or
    `Default` (any case) for all of them; the `Veterancy` fields name a
    level first, and the others set all four levels. The targets are read
    before the value, and nothing is set if any token fails. EA reads an
    unknown damage type as -1 and writes before the table; the community
    tree reports invalid data, and so does the port. FX lists are looked
    up (and keyed) like `FXListAtBonePos`. Both trees parse identically
    otherwise.
17. Shared field parsers: angles are degrees times `PI / 180` (`PI` is
    `3.14159265359f`); durations are milliseconds times `30 / 1000`, rounded
    up for whole frames; velocities are per second times `1 / 30`, all in
    `float`. A random variable is `<low> <high> [distribution]`, `UNIFORM`
    when the name is missing. EA's distribution name table lacks its
    terminator, so an unknown name reads past it; the port reports it as
    invalid data, as the community tree does. Lookup lists (shake and
    scorch types) match in any case. Bit lists take plain names (replacing
    the bits) or `+`/`-` names (changing them), not both; `NONE` clears
    them. Angular velocities are degrees per second times
    `(1 / 30) * (PI / 180)`, the factors multiplied first. Every INI error code the original throws is the same value,
    `ERROR_BAD_INI`; the port's error kinds only add detail.
18. `parseAndTranslateLabel` looks labels up in the string table at once. The
    string table is not ported, so the port keeps the label key.
19. Map overrides (`INI_LOAD_CREATE_OVERRIDES`) of `Science` and `Rank` are
    not ported and are reported as such.
20. `Object` and `ObjectReskin`: template names are not keyed and match
    case-sensitively; IDs count from 1. A new template copies
    `DefaultThingTemplate` when that exists, marking its armor sets,
    weapon sets and modules as copied, and is stored before its block is
    read, so a failed block keeps it as read so far. Defining a name again
    reads over the stored template (only a debug assertion objects). A
    reskin is created before its source is checked, then copies the source
    except name and ID and reads only `Draw`, the geometry fields, the
    fence fields and the two `MaxSimultaneous` fields. After a successful
    block a template with no shadow texture gets `shadow` (sphere,
    cylinder) or `shadows` (box); a copy keeps the default's, which is
    already filled in. The first armor or weapon set a copy reads drops the
    copied ones. Each module line drops the copied modules sharing one of
    its interfaces, except inheritable ones (the default auto-heal survives
    only on trainable templates) and those overrideable by like kind
    (dropped for a module of the same name, for the 16 kinds immune to the
    GPS scrambler, and for templates of none of its four candidate kinds).
    `Body` takes only body modules and the other fields none; an unknown
    module dereferences null data in the original and is invalid data in
    the port. The tag is keyed after the module's data block; duplicate
    tags are checked only by debug builds. `AddModule`, `RemoveModule`,
    `ReplaceModule`, `InheritableModule` and `OverrideableByLikeKind`
    cannot nest, and their mode lives on the template, so a block that
    fails inside one leaves it set. `ReplaceModule` must use the same
    module under a new tag. `Locomotor` needs an AI module, none of which
    is ported. `UnitSpecificSounds` and `UnitSpecificFX` keep the first
    entry per name. `MaxSimultaneousLinkKey`, armor, damage FX, weapon
    and science names are keyed as read. The 218 module registrations
    (199 game, 19 W3D) and their interface masks are generated from both
    trees, which agree; all 202 module types the stock files use are among
    them. `ModuleData` itself reads no fields (any field dereferences a
    null table in the original). The two trees differ only in Generals-only
    branches and code after loading.
21. Module data: a class reads its base classes' tables first, and the
    first table naming a field wins. Bodies (`ActiveBody`, `HighlanderBody`,
    `ImmortalBody`, `StructureBody`, `HiveStructureBody`, `UndeadBody`) and
    die modules (`DestroyDie`, `KeepObjectDie`, `DamDie`, `FXListDie`,
    `CrushDie`, `CreateCrateDie`, `CreateObjectDie`, `EjectPilotDie`,
    `SpecialPowerCompletionDie`, `RebuildHoleExposeDie`, `UpgradeDie`,
    `InstantDeathBehavior` and the five `SlowDeathBehavior` variants) are
    ported. The `FX`, `OCL` and `Weapon` lists of instant and slow deaths
    take one or more names, each looked up (and keyed unless `None`) and
    kept even when not found; a slow death names a phase first, and marks
    an effect kind as loaded only when a name in it is found. Damage type
    flags start with every type set, take `ALL`, `NONE` and `+`/`-` names
    only, and an unknown name makes the original's bit set throw. Audio
    events keep their previous name for `NoSound`; special powers match by
    exact name and keep nothing when not found; particle system names are
    kept as written. `FXListDie` starts active, as the original's comment
    explains. The community tree adds `TransferSelection` to
    `CreateObjectDie`, which retail data does not use; the port follows
    EA's table.
22. Draw modules: `W3DModelDraw` and the twelve other draw data classes
    (tank, truck, tank-truck, the three Overlord draws, police car,
    dependency, science, supply, prop, laser, projectile stream and tree)
    are ported. `DefaultConditionState` must come first, at most once and
    with nothing after it; every later `ConditionState` and
    `TransitionState` starts as a copy of it, with its animations marked
    as copied so that the first `Animation` or `IdleAnimation` replaces
    them, and show/hide entries updated by name in any case. Without a
    default the first state must be `NONE`; with one, no state may be
    `NONE`. Conditions may not repeat any state's (aliases included) or
    use `IgnoreConditionStates` bits. `AliasConditionState` adds
    conditions to the previous state and reads no block. Every state
    needs a `Model` (`None` is no model); idle and normal animations do
    not mix, and idle animations and transitions must play `ONCE` or
    `ONCE_BACKWARDS`. A transition's two names are lowercased and keyed,
    source first, and it may not set `TransitionKey` or
    `WaitForStateToFinishIfPossible`, which elsewhere are keyed even when
    `None`. Turret bones are lowercased and keyed unless `None`; bones
    become public bones once each. Both trees parse these classes alike.
23. AI and physics: `AIUpdateModuleData` (read by `AIUpdateInterface`,
    `TransportAIUpdate` and `WanderAIUpdate`) and its eleven subclasses,
    `TurretAIData` and `PhysicsBehavior` are ported. A `Turret` or
    `AltTurret` is a sub-block up to `End`, at most once each per module;
    `ControlledWeaponSlots` adds to the slots already set. A module with AI
    data drops any earlier one, and the object's `Locomotor` field goes to
    the first behavior module with AI data (invalid without one, and not a
    reskin field): a set name, then locomotor names that must exist, each
    keyed, `None` skipped. Naming a set twice is invalid except when
    creating overrides. Copied templates share module data, as the
    original's pointers do. `PhysicsBehavior`'s constructor looks up the two
    vehicle crash weapons by name, and its frictions per second become per
    frame while the defaults are per frame already. Two values depend on
    `GameData.ini`'s gravity, which modules do not read yet: the minimum falling
    speed for damage (kept as the height read, 40 by default, with the
    original's `heightToSpeed` as a method) and the Chinook's default
    rappel speed (kept as `None` unless read, with the default as a
    method). Jet aircraft keep the constructor's lock-on spin of 720 as
    written, unconverted. Both trees have the same tables and constructor
    values.
24. Upgrades and containers: `UpgradeModuleData` (read by seven upgrade
    modules) and its thirteen subclasses read the upgrade conditions
    (`TriggeredBy`, `ConflictsWith`, ...) before their own fields;
    `OpenContainModuleData` and its eleven subclasses read their own fields,
    then the die conditions, then the subclass's. Garrisons, transports
    (and their helix, Internet hack, rider and Overlord subclasses), mob
    nexuses and tunnels start allowing only infantry inside; open, heal,
    parachute and cave containers allow everything. Naming kinds replaces
    the allowed set. `InitialRoster` and `InitialPayload` take a template
    name and an optional count, 1 by default; `ShowSubObjects`,
    `HideSubObjects` and `PayloadTemplateName` add to their lists. A rider
    names a model condition, weapon set flag, object status, command set
    and locomotor set. EA's list of maximum health change types lacks its
    terminating null, so an unknown name reads past it; the community tree
    adds one, and the port reports invalid data. `UpdateModuleData`,
    `CollideModuleData` and `DamageModuleData` read nothing, but unlike
    `ModuleData` itself report an unknown field as one. Both trees have the
    same tables and constructor values.
25. Updates and damage effects: `FlammableUpdate`, `LifetimeUpdate`,
    `ProductionUpdate` and `TransitionDamageFX` are ported. Production
    starts with nine queue entries and processes only while held;
    `QuantityModifier` adds a template name and an optional count, 1 by
    default, and naming disabled types replaces the default. Durations
    accept what `sscanf`'s `%u` does, so a negative one wraps.
    `TransitionDamageFX` has twelve numbered FX list, OCL and particle
    system slots for each of the damaged, really damaged and rubble
    states, named only as its table spells them (`DamagedFXList1` to
    `RubbleParticleSystem12`). Each places its effect at `Bone:<name>
    RandomBone:<bool>` or `Loc: X: Y: Z:`, then names it after `FXList:`,
    `OCL:` or `PSys:`; labels match in any case. The original's comments
    call the bone flag `BoneRandom`, which its code rejects, as the port
    does. A location replaces a bone but keeps the bone's name. The OCL
    and particle system slots pass the slot itself as the store, which
    lands on its effect pointer, so they read as the FX lists do. All
    three damage type masks start full. Both trees have the same tables
    and constructor values; the community tree's changes to these classes
    are at run time.
26. Detection, hunting, toppling and creation: `StealthDetectorUpdate`,
    `CommandButtonHuntUpdate`, `ToppleUpdate` and the three create modules
    with data (`VeterancyGainCreate`, `GrantUpgradeCreate`,
    `LockWeaponCreate`) are ported. `CommandButtonHuntUpdateModuleData`
    extends `ModuleData` directly, not `UpdateModuleData`; both tables
    are empty, so it reads alike. Stealth detectors check every frame by
    default; hunting scans once a second out to 9999; toppling kills when
    finished by default. `ToppleUpdate`'s field for that is
    `KillWhenFinishedToppling`, and its percentages stop at '%'.
    `ScienceRequired` keys the name, then requires the science to exist.
    `SlotToLock` reads the weapon slot lookup list, which matches names in
    any case as an index list does. Both trees have the same tables and
    constructor values.
27. Weapons, poison, exits and healing: `PoisonedBehavior`,
    `FireWeaponWhenDeadBehavior`, `DefaultProductionExitUpdate`,
    `FireWeaponUpdate`, `AutoFindHealingUpdate` and `BaseRegenerateUpdate`
    are ported. Firing on death reads its own fields, then the upgrade
    conditions, then the die conditions. `AutoFindHealingUpdateModuleData`
    extends `ModuleData` directly and heals below 25% health, never above
    95%. `BaseRegenerateUpdateModuleData` (defined in the misspelled
    `BaseRenerateUpdate.cpp`) adds an empty table, so it reads as
    `UpdateModuleData` does. The community tree changes only who gets the
    credit for poison kills, at run time; both trees have the same tables
    and constructor values.
28. Special powers: `SpecialPowerModuleData` and its eight subclasses with
    data are ported; `SpecialAbilityModuleData` declares no table, so
    `SpecialAbility` reads the base's. The special power is found by exact
    name and is nothing when missing. `UpgradeOCL` and
    `UpgradeMoneyAmount` take a science (keyed, then required to exist)
    and an object creation list or amount, each line adding one.
    `CashBountyPower`'s `UpgradeBounty` is compiled out (`NOT_IN_USE`), so
    it is an unknown field. OCL powers create at the map edge near the
    source by default; fire weapon powers fire one shot. The community
    tree adds `StartsReady` to the base table, which retail data does not
    use; the port follows EA's table.
29. Abilities, countermeasures, trains and slaves: `SpecialAbilityUpdate`,
    `CountermeasuresBehavior`, `HeightDieUpdate`, `RailroadBehavior`,
    `LaserUpdate` and `SlavedUpdate` are ported. Ability ranges start at
    10,000,000; its table names `ApproachRequiresLOS` twice, the first
    winning. Countermeasures read the upgrade conditions after their own
    fields; their volley arc is in degrees, stored in radians.
    `RailroadBehaviorModuleData` extends `PhysicsBehaviorModuleData`: the
    physics constructor (with its weapon lookups) and table come first,
    and `CarriageTemplateName` adds to its list. `LaserUpdate` is a
    client update. Fields the constructors leave unset (countermeasures'
    `ReactionLaunchLatency`, slaves' `RepairRange`) start at zero; slaves
    read their repair times as unsigned durations into `Int` fields.
    Both trees have the same tables and constructor values.
30. Docks, exits, projectiles, minefields and mobs: `DockUpdateModuleData`
    and its repair, railed transport, supply center and supply warehouse
    subclasses; the queue, supply center and spawn point production
    exits; `PointDefenseLaserUpdate` (which extends `ModuleData`
    directly); `DumbProjectileBehavior`; `GenerateMinefieldBehavior`; and
    `MobMemberSlavedUpdate` are ported. Docks allow passing through by
    default; repair docks heal in one frame unless told otherwise.
    Unguided projectiles live 300 frames by default. The minefield's
    default distance and density come from `GameData.ini`
    (`StandardMinefieldDistance`, 40, and `StandardMinefieldDensity`,
    0.01), which modules do not read yet: they are kept as `None` unless read,
    with the defaults as methods. The minefield reads the upgrade
    conditions after its own fields. A mob member's crisis bail time is a
    plain frame count, not a duration. The supply center exit's stealth
    time, which its constructor leaves unset, starts at zero. Both trees
    have the same tables and constructor values.
31. Spawners, hordes, collapses and bone effects: `SpawnBehavior`,
    `PropagandaTowerBehavior`, `DeletionUpdate`, `HordeUpdate`,
    `AnimationSteeringUpdate`, `AutoDepositUpdate`,
    `StructureCollapseUpdate`, `ParkingPlaceBehavior`, `RadarUpdate` and
    `BoneFXUpdate` are ported. Values their constructors leave unset
    (the spawner's damage types to pass on, the collapse's
    `MaxBurstDelay`) start empty or at zero. `SpawnTemplateName` adds
    names on each line, while `HordeUpdate`'s `FlagSubObjectNames`
    replaces them. A collapse's `OCL` and `FXList` lines name a phase,
    then one or more lists, each kept even when not found; its per-phase
    counts are always one. `UpgradedBoost` reads
    `UpgradeType:<name> Boost:<amount>`, the labels in any case; EA
    crashes when the `Boost` label is missing, which is invalid data here
    as in the community tree. Bone effects (`<state><kind><1 to 8>`,
    the states including `Pristine`) read `Bone:<name> OnlyOnce:<bool>
    <min> <max>`, the two delays durations set as a uniform range, then
    a label and the effect; only bones are accepted. Every slot plays
    once by default, and all three damage type masks start full. Both
    trees otherwise have the same tables and constructor values.
32. Crates, bridges, superweapons and traps: `CrateCollideModuleData`
    (which `HealCrateCollide` and `ShroudCrateCollide` use as is) and
    `ConvertToCarBombCrateCollide`, `ParticleUplinkCannonUpdate`,
    `BridgeBehavior`, `MissileLauncherBuildingUpdate`,
    `RadiusDecalUpdate` (no fields), `SpectreGunshipUpdate`,
    `CleanupHazardUpdate`, `DemoTrapUpdate` and
    `DynamicShroudClearingRangeUpdate` are ported. The community tree's
    `AllowMultiPickup` crate field is not read. The car bomb crate's
    range of effect has no field. The uplink cannon reads its damage
    type as a single name (`LASER` by default) and its death type
    (`LASERED`). Bridge effects read `FX:<list>` or `OCL:<list>`, then
    `Delay:<ms>` and an optional `Bone:<name>`, the labels in any case;
    a list not found is kept. Weapon slots are `PRIMARY`, `SECONDARY`
    or `TERTIARY` in any case. Both trees otherwise have the same
    tables and constructor values.
33. Topples, EMPs, periodic lists and deployments:
    `FireOCLAfterWeaponCooldownUpdate` (upgrade conditions after its own
    fields), `HijackerUpdate`, `StructureToppleUpdate`,
    `TechBuildingBehavior`, `AssistedTargetingUpdate`, `EMPUpdate`,
    `FloatUpdate`, `OCLUpdate`, `PowerPlantUpdate`,
    `SpectreGunshipDeploymentUpdate` and `VeterancyCrateCollide` are
    ported. The cooldown update's `OCLLifetimePerSecond` is a plain
    count. A toppling structure's `OCL` lines name a phase (`INITIAL`,
    `DELAY` or `FINAL`) and then lists, as collapses do; `AngleFX`
    reads degrees and a list, converted as `angle * PI / 180`; its bone
    effects have no field. `FactionOCL` reads `Faction:<side>
    OCL:<list>` as `UpgradedBoost` reads its pair, a missing `OCL`
    label being invalid data rather than EA's crash. The gunship
    deployment reads only five fields; the radii, orbit time and
    templates it never sets start at zero or empty, and it creates the
    gunship at the edge farthest from the target by default. Both
    trees otherwise have the same tables and constructor values.
34. The remaining crates and damage reactions: the money, sabotage,
    salvage, unit and hijacked vehicle crates, `FireWeaponCollide`,
    `FireWeaponWhenDamagedBehavior` and `SpyVisionUpdate` (both reading
    the upgrade conditions after their own fields), `OverchargeBehavior`,
    `RebuildHoleBehavior` and `PilotFindVehicleUpdate` are ported. The
    hijacked vehicle crate and the command center, fake building and
    superweapon sabotage crates add no fields, so they read the plain
    crate's table and are kept as plain crate data. The money crate's
    `UpgradedBoost` is `AutoDepositUpdate`'s. Spy vision watches every
    kind of object by default. The pilot's `MinHealth` is a plain real,
    not a percentage. Both trees have the same tables and constructor
    values.
35. Battle plans, mines, missiles and geometry: `BattlePlanUpdate`,
    `FireSpreadUpdate`, `StickyBombUpdate`, `MinefieldBehavior`,
    `NeutronMissileUpdate`, `WeaponBonusUpdate`,
    `DynamicGeometryInfoUpdate` and its firestorm subclass,
    `NeutronBlastBehavior`, `TensileFormationUpdate` and
    `WaveGuideUpdate` are ported. Mines are set off by enemies and
    neutrals by default (`DetonatedBy` names `ENEMIES`, `NEUTRAL` or
    `ALLIES`) and check for their creator's death once a second. A
    weapon bonus update gives no condition (-1) until one is named. The
    firestorm reads `ParticleSystem1` to `ParticleSystem16`, numbered
    without leading zeros. Both update through the frame loop: after the
    starting delay (at least a frame) each frame interpolates the height
    and radii by `m_timeActive / TransitionTime` and calls
    `setGeometryInfo` (`GeometryInfo::set` normalizes a sphere's and a
    cylinder's radii, and the partition re-registers the object); past the
    transition it reverses once if asked, else finishes. The firestorm then
    deals `DamageAmount` `FLAME`/`BURNED` damage every
    `DelayBetweenDamageFrames` (from frame 0) to every object in its
    bounding circle (`FROM_BOUNDINGSPHERE_2D`, itself included) not more
    than `MaxHeightForDamage` above it; its particle systems, FX list,
    scorch mark and academy statistic are client or advice records. Both trees have the same tables and
    constructor values.
36. The last modules: `BeaconClientUpdate` (a client update),
    `BunkerBusterBehavior`, `CheckpointUpdate`, `EnemyNearUpdate`,
    `FlightDeckBehavior`, `GrantStealthBehavior`, `LeafletDropBehavior`,
    `SmartBombTargetHomingUpdate`, `SupplyWarehouseCripplingBehavior` and
    `ProneUpdate` are ported, so every registered module type reads its
    data. A flight deck's data is AI update data, read after the AI
    update table, and counts as AI module data. Its runway `Spaces`,
    `Taxi` and `Creation` lines replace the bone names, while `Takeoff`
    and `Landing` set the start and end bones given, keeping a bone left
    out. Granted stealth affects every kind of object by default; its
    active, burst and healing values have no field and start at zero. A
    bunker buster's `CrashThroughBunkerFXFrequency` is a duration, though
    its default of 4 is a frame count. Both trees have the same tables
    and constructor values.

The `object-coverage` diagnostic reads each of the 2,103 stock `Object` and
`ObjectReskin` blocks on its own after the files before them: all 2,103
parse completely. The installation test checks this.

37. Upgrades: `Upgrade` blocks are ported with `UpgradeCenter::init`, which
    the engine runs just before the upgrade files load
    (`GameData::init_upgrade_center` here). It makes the object upgrades
    `Upgrade_Veterancy_VETERAN`, `_ELITE` and `_HEROIC` through
    `newUpgrade("")`, so it keys `DefaultUpgrade`, the empty name and the
    three veterancy names, and they take mask bits 0 to 2. A block keys its
    name first; a name already defined is read again into the same template
    and keeps its bit (`SupW_Upgrade_AmericaPointDefenseDrone` is defined
    twice in the stock file, leaving 85 upgrades). Otherwise the new
    upgrade copies `DefaultUpgrade` when that exists, which keys
    `DefaultUpgrade` again, and takes the next mask bit. EA's mask has 128
    bits and `std::bitset::set` throws past them; that is an
    `InvalidData` error here. The community tree raises the limit to 512.
    The original keeps its list newest first; the store keeps creation
    order, and lookups take the newest match. Display names, sounds and
    button images are kept as written.
38. AI data: the `AIData` block has no name and reads into the one
    `TAiData`, with the original constructor values (an idle wait of one
    frame, guard scans every 15 and 30 frames, line-of-sight attacks, and
    so on). `SideInfo <side>` reads again into a side already listed
    (matched with case) and otherwise adds one before its block is read,
    so a failed block keeps it. Its memory pool zeroes a new side, so its
    five skill sets start empty; naming a skill set empties it first. A
    skill set holds `MAX_AI_UPGRADES` (20) sciences: a further `Science`
    line is ignored unread. Each science is keyed and must exist; one that
    cannot be purchased is not kept (the original crashes there in debug
    builds only). `SkirmishBuildList <side>` is stored only once its block
    is read, replacing a list already given for that side in its place.
    Each `Structure <template>` joins its list once read. `Location` sets
    only `X` and `Y`; `Rebuilds` is read as a signed int into an unsigned
    field, so -1 is unlimited; `Angle` is degrees stored as radians;
    `RallyPointOffset` is read into a field the original never applies, and
    `AutomaticallyBuild` defaults true. The original links side infos and
    build lists newest first; the store keeps creation order. Both trees
    have the same tables and constructor values.
39. Crates: `CrateData <name>` copies `DefaultCrate` when that exists (names
    match with case and are not keyed) and is stored before its block is
    read. A name already defined is read again into the same template,
    adding to its crate objects (the original crashes there in debug
    builds only). The veterancy level starts at `LEVEL_INVALID` and the
    killer science at `SCIENCE_INVALID`. `CrateObject = <crate> <chance>`
    reads the chance with `sscanf("%f")`, so a trailing `%` is ignored and
    not a percentage. `Crate.ini` also defines the 11 crate objects, read
    as ordinary `Object` blocks. Both trees have the same tables and
    constructor values.
40. Game data: every `GameData` block reads into the one `GlobalData`
    through the retail field table (336 fields). Fields only debug and
    internal builds read, and the surrender fields (`ALLOW_SURRENDER` is
    never defined), are unknown fields as in retail. Defaults are the
    constructor's: terrain LOD `AUTOMATIC`, afternoon,
    no starting cash (`DefaultStartingCash` then sets the money a player
    without one gets), every health and weapon bonus 1, and terrain lights
    pointing down. Unsigned bytes outside 0 to 255 are invalid data.
    `WeaponBonus = <condition> <field> <percent>` sets one multiplier, and
    each `StandardPublicBone` appends. A later block only changes what it
    names. The original then applies the user's `Options.ini` preferences
    (mouse, scrolling, network, gamma and resolution) after each block;
    that is not ported, nor are override loads. Default `GameData.ini` and
    `GameData.ini` load first in engine order, before `Science.ini`, and
    key no names.
41. Water and weather: `WaterSet <time of day>` matches the time of day
    names without case, `NONE` included (an unknown name is invalid
    data), and reads into that setting, which starts all zero, whatever
    the load type. Its colors are `RGBAColorInt`s, read as
    `parseColorInt` reads (alpha 255 if absent) but kept unpacked.
    `WaterTransparency` and `Weather` create their setting on the first
    block; a second is invalid data unless it creates overrides, which
    are not ported. EA's transparency constructor sets the radar color to
    140, 140 and 255 unscaled in a 0 to 1 color, so an unread radar color
    is far out of range; the community tree sets 0.55, 0.55 and 1, and its
    `SnowManager::reset` also deletes the weather setting so the next
    `Weather` block is a first one again. The EA values are kept here.
42. Game LOD (`GameLOD.ini` and `GameLODPresets.ini`, which
    `GameLODManager::init` loads): `StaticGameLOD` and `DynamicGameLOD`
    name a level without case (`Low`, `Medium`, `High` and `Custom`, or
    `VeryHigh` for dynamic ones); an unknown level reads nothing, leaving
    the block's lines to be read as blocks. Neither field table has an end
    marker, so an unknown field reads past it in the original; here it is
    an unknown field. `LODPreset <level> <cpu> <mhz> <video> <memory>` and
    `BenchProfile <cpu> <mhz> <int> <float> <memory>` sit on one line; a
    level keeps at most 32 presets and the manager 16 profiles, further
    ones being ignored. A `Custom` preset indexes past the original's
    arrays and is invalid data here. `ReallyLowMHz` defaults to 400. The
    community tree ends both tables and adds a static `VeryHigh` level;
    neither is adopted. Choosing a level from the user's options or a
    benchmark is not ported. The stock files give 6, 17 and 11 presets for
    low, medium and high, 4 bench profiles and 600 MHz.

43. Command buttons and sets (`CommandButton.ini` and `CommandSet.ini`,
    after the default `CommandButton.ini`): `Command` and the `Options`
    flags match their names without case; `RadiusCursorType` and
    `ButtonBorderType` too. `Object` names a template, `None` or an
    unknown name giving none; `Upgrade`, `Science` and `SpecialPower`
    look theirs up by name, and the upgrade lookup keys the name. A button
    defined twice is read again into the same button, which only debug
    builds of the original stop on. A set defined twice is invalid data,
    as is a button a set names that does not exist; a set's positions run
    from 1 to 18, so 19 is an unknown field. Linking each special power
    button to its science (`postProcessCommands`) and the button images
    are not ported. The community tree checks that special power buttons
    name a special power, in debug builds only, and keeps a legacy command
    name for Generals; neither applies. The stock files give 820 buttons
    and 472 sets.

44. Campaigns (`Campaign.ini`, which `CampaignManager::init` loads by
    itself): campaign and mission names are lowercased, and one defined
    again (without case) replaces the earlier one, the new one going last.
    A campaign's `FirstMission` and a mission's `NextMission` keep their
    case and are lowercased when `getNextMission` looks them up, while
    `getMission` compares the name as given. `BriefingVoice = NoSound`
    leaves the voice as it was. The stock file gives 17 campaigns (9 of
    them challenges) whose missions each chain from the first. Runtime
    selection is kept: `set_campaign` matches without case and starts at
    the first mission; an unknown campaign clears the campaign, mission
    and rank points and resets the difficulty, leaving victory alone.
    `set_campaign_and_mission` with an empty mission goes through
    `set_campaign`; otherwise the mission is compared as given and an
    unknown campaign leaves the selection alone. Selection is by list
    index, so it is only meaningful after the INI load; a replacement
    moves the entry. `goto_next_mission` does nothing without both a
    campaign and a mission.
    `current_mission_number` is 0-based from -1, walking to the last index
    when a campaign has no current mission, and `rank_points` always
    returns 0.

45. Challenge generals (`ChallengeMode.ini`, which
    `ChallengeGenerals::init` loads by itself): the `ChallengeGenerals`
    block takes no name, and `GeneralPersona0` to `GeneralPersona11` each
    open a block of fields over that position, so a later block adds to
    what it had. The original leaves `StartsEnabled` uninitialized; it is
    false here, and the stock file sets it for every position. The
    lookups by campaign, bio name and player template ignore case, and
    an empty name finds the first position left empty. The images keep
    their names, mapped images not being ported. The community tree loads
    a `ChallengeMode` directory instead of the one file; that is not
    adopted. In the stock file the first nine generals start enabled and
    name the challenge campaigns, and the last three are placeholders
    (`unimplemented`).

46. Map cache (`Maps\MapCache.ini`, which `MapCache::loadStandardMaps`
    loads): `MapCache <name>` decodes the name as quoted printable (`_`
    and up to two hex digits, any other character counting as 0; a lone
    `_` at the end or a decoded zero byte ends it) and keeps the map under
    it lowercased, replacing one of that name. The fields are read into a
    reader the original leaves uninitialized on the stack, so one a block
    leaves out is whatever was there; it is zero here. `displayName` is
    read and not used. The display name is the game text of the decoded
    `nameLookupTag` or, without one, the name after its last `\`, with
    ` (<players>)` added for two players or more; game text is not ported,
    so the port keeps which of the two it is. A map whose display name is
    empty is left out, which here only a tagless name ending in `\` with
    fewer than two players can give. A name without `\` makes the
    original read from address 1, and more than 8 players reads past its
    start positions; both are invalid data here. Only the players' start
    positions (`Player_<n>_Start` for n up to `numPlayers`) and
    `InitialCameraPosition` are kept as waypoints, and supply and tech
    positions keep their order. The community tree also marks each map as
    existing; that is not adopted. The stock file gives 150 maps, all
    official, 64 of them multiplayer and 68 with a lookup tag, with 333
    start positions, 1,610 supply positions and 867 tech positions.

47. Game text (`GameText.cpp`, not an INI file): a retail build tries
    `data\Generals.str` first and then `data\<language>\Generals.csf`;
    the Steam install has no `.str` file, and only the compiled file is
    ported. Its header must begin `CSF `; its label count sizes the table,
    and entries never read stay in it with an empty label, so an empty
    label finds empty text. A record that is not a label or string drops
    all the text, after which every fetch returns the original's
    `***FATAL*** String Manager failed to initilaize properly`; here so
    do records cut short, labels or strings longer than the original's
    buffers, and more labels than counted, which overrun the original's
    arrays. Only a label's first string is used: its characters are
    stored inverted, a stored zero (or a stored 0xFFFF) ends it, and
    `stripSpaces` drops leading, repeated and trailing spaces and those
    beside a newline or tab. A label is fetched without case, else the
    text is `MISSING: '<label>'`; of labels that differ only in case the
    original finds whichever its sort and binary search land on, the
    first here (the stock file has none). The community tree adds
    formatting and substitution fetches, not adopted. The English file
    gives 6,422 strings, 2 with speech; with it, 3 of the stock maps'
    lookup tags have no text.

48. Audio events (`Music.ini`, `SoundEffects.ini`, `Speech.ini` and
    `Voice.ini`, each after its `Default` file, as `AudioManager::init`
    loads them): `MusicTrack`, `AudioEvent` and `DialogEvent` name an
    event matched exactly. Defining one gives the event already of that
    name, if any, and then copies `DefaultMusicTrack`,
    `DefaultSoundEffect` or `DefaultDialog` over it when that exists: a
    default copies itself, and an event defined again starts over from
    the default rather than adding to what it had. With a default, a
    music track's name is added to the track list each time it is
    defined, the default's own included. The event info has no
    constructor, so one read without a default starts from whatever its
    memory held; zero here. `PitchShift <min> <max>` keeps
    `1 + percent / 100`; `Delay <min> <max>` is not checked outside debug
    builds. A sounds list splits the rest of the line on spaces, tabs,
    commas and `=`, replacing the list. The field table has no end marker,
    so an unknown field reads past it in the original; it is an unknown
    field here. The community tree ends the table; not adopted. The stock
    files give 4,048 events: 69 music tracks (all listed, the default
    first), 1,410 sound effects and 2,569 dialog events.

49. Audio settings and miscellaneous sounds (`AudioSettings.ini`
    before the event files, `MiscAudio.ini` after them): both blocks take
    no name and read into the one structure. The settings are allocated
    without a constructor, so fields the file leaves out are whatever the
    memory held; zero here. A speaker type is read as an ASCII string, so
    unquoted it is one token, and matched exactly against the six speaker
    types, anything else giving 0 (`2 Speakers`). `MiscAudio`'s 36 fields
    each name an event, `NoSound` leaving it as it was. The community
    tree adds three settings (`Use3DSoundRangeVolumeFade`,
    `3DSoundRangeVolumeFadeExponent`, `DefaultMoneyTransactionVolume`);
    they are unknown fields here. The stock settings choose `5.1 Surround`
    for 3D sound, a 4 MB audio footprint and a 60 frame fade, and two of
    the miscellaneous sounds are left unset.

50. EVA events (`Eva.ini`, which `Eva::init` loads by itself):
    `EvaEvent <message>` matches the 53 message names without case, an
    unknown name being the message `EVA_Invalid`; the names array's
    trailing `EVA_INVALID` is never matched. A message already defined
    (any second unknown name included) reads nothing, leaving the block's
    lines to be read as blocks. A new event starts at priority 1, 900
    frames between checks and 150 to expire, and each `SideSounds` block
    is added to its list. The community tree loads an `Eva` directory
    instead of the one file; not adopted. The stock file defines 49
    events with 559 side sound lists; the own and allied GPS scrambler
    and sneak attack launches have none.

51. Language and videos (`Data\<language>\Language.ini`, which
    `GlobalLanguage::init` loads, `Language9x.ini` only on Windows 9x; and
    the default and main `Video.ini`): `Language` takes no name. A font
    is `getNextQuotedAsciiString`, a size and a bold flag: a quoted name
    ending in its own token loses its quotes; otherwise the next token up
    to a quote follows after a space, unless it is a single character or
    has a tab second, when it is dropped. A lone quote leaves the
    original's buffer uninitialized and is invalid data here (the
    community tree clears it). Fonts not read are 12 point Arial Unicode
    MS, not bold; each `LocalFontFile` goes first in its list; the font
    size adjustment scales by the horizontal resolution over 800, damped
    by `ResolutionFontAdjustment` (0.7), clamped to 1 to 2 and floored.
    `Video <name>` reads a new video and replaces the one with the same
    name (exactly), whole, else goes last; an unquoted `Comment` keeps its
    first word. The community tree adds `ResolutionFontSizeMethod`, an
    unknown field here. The stock English file uses Arial Unicode MS with
    no local fonts and 14 point Times New Roman windows; there are 41
    videos.

52. Draw group numbers (`DrawGroupInfo.ini`, which `GameClient::init`
    loads): the block takes no name. Each draw position is a union of a
    pixel and a percent offset with a flag saying which to read: the
    `Pixel` field sets the integer and the flag, the `Percent` field the
    real and clears it; the port keeps which was set last. The defaults
    are 10 point Arial, the player's color with a white text color and an
    opaque black shadow offset by -1, -5% across and -10 pixels up. The
    font name is a quoted ASCII string. The community tree matches. The
    stock file turns off the player's color, offsets the shadow by 1 and
    places the number at -20%.

53. Header templates (`Data\<language>\HeaderTemplate.ini`, which
    `HeaderTemplateManager::init` loads, the `9x` file only on Windows
    9x): `HeaderTemplate <name>` matches the name exactly; one defined
    again is read again into the same template, which only debug builds
    stop on, and a new one goes first in the list, so lookups find the
    latest. The font is a quoted ASCII string, then `Point` and `Bold`;
    making the game fonts is not ported. The stock English file defines
    15 templates.

54. Mouse (`Mouse.ini`, which `Mouse::parseIni` loads): `Mouse` takes no
    name; its redraw mode starts as Windows cursors when `GlobalData`'s
    `m_winCursors` is on (the default) and W3D ones otherwise.
    `MouseCursor <name>` matches the 40 retail cursor names without case
    (the demoralize and surrender cursors are compiled out) and keeps the
    name as written; an unknown name reads nothing, leaving the block's
    lines to be read as blocks. A cursor starts with a 16, 16 hot spot,
    one frame at 20 frames a second, one direction, a scale of 1 and
    looping; its text colors' alpha is left uninitialized, zero here.
    Neither field table has an end marker, so an unknown field reads past
    it in the original; it is an unknown field here, as in the community
    tree, which ends both tables. The stock file names 37 cursors (not
    `None`, `Build` or `InvalidBuild`), keeps Windows cursors and uses 8
    point Arial tooltips.

55. Mapped images (`ImageCollection::load`: any `MappedImages` files in
    the user data directory, then `Data\INI\MappedImages\TextureSize_<n>`
    and `HandCreated`, each directory's own files before those below it):
    images are kept by the lowercased name's name key, which finding and
    adding each make, so a name defined again in any case is read again
    into the image, keeping its first spelling. `Coords` in texels is
    divided by the texture size read so far, where that is not zero, and
    sets the image size to right - left by bottom - top; a `Status` with
    `ROTATED_90_CLOCKWISE` swaps the size read so far, and the swap stays
    when the status is later cleared. A new image's coordinates run from
    0 to 1. The community tree matches. The stock 512 texel directory and
    the hand-made images give 18 files and 1,324 images, 5 of them
    rotated.

56. Credits (`Credits.ini`, which `CreditsManager::load` loads): the
    block takes no name. `Style` names a style without case; `Blank` adds
    a blank line and `Text` a quoted string in the current style. In the
    column style a text fills the second column of the last line when that
    is a column line still open, else starts one; a column with no line
    before it reads the original's empty list, invalid data here. Shown
    text is empty for `<BLANK>`, the game text for anything with a `:`,
    else the text widened. After loading, scroll rates below 1 become 1;
    the font height measured then is not ported. The community tree loads
    a `Credits` directory instead; not adopted. The stock file gives 515
    lines (3 titles, 83 minor titles, 259 normal, 170 blank), all of whose
    labels have English text, scrolling up 2 pixels a frame.

57. 2D animations (`Animation2D.ini`, which `Anim2DCollection::init`
    loads after the mapped images): `Animation <name>` matches exactly; a
    name already defined reads nothing, leaving the block's lines to be
    read as blocks, and a new template goes first in the list before its
    fields are read, so one that fails to parse stays listed.
    `NumberImages` must be at least 1 and allocates the frames anew,
    empty. `Image` fills the first empty frame with a mapped image found
    by name (keying it), skipping a name not found; a frame beyond the
    count, including any before `NumberImages`, is invalid data.
    `ImageSequence <base>` needs the count first and finds `<base>000`
    onwards, each of which must exist. `AnimationDelay` is milliseconds
    rounded up to frames and cut to 16 bits; the mode defaults to `LOOP`.
    The community tree matches. The stock file gives 14 animations with
    170 frames, every one found.

58. `ControlBarResizer`: the original's handler has its whole body
    commented out, and the resizer's `init`, which would load
    `ControlBarResizer.ini`, is commented out too. The block reads nothing,
    not even its name, so any lines after it are read as blocks.

59. Shell menu schemes (the default and main `ShellMenuScheme.ini`): the
    name is lowercased, and a scheme of that name is removed and the new
    one goes last. Each `ImagePart` and `LinePart` block adds an image or
    a line. An image's constructor sets the size's x twice and leaves y
    uninitialized (the community tree too); zero here. Its `ImageName`
    looks the mapped image up, keying the name, and keeps none when not
    found. A line starts 1 wide in `GAME_COLOR_UNDEFINED` (white with zero
    alpha). The stock files define one empty scheme, `mainmenu`.
60. Window transitions (`WindowTransitions.ini`): a group keeps its name as
    written. `getNewGroup` returns no group for a name already used in any
    case, and the original then parses into that null group and crashes
    (the community tree too); `INI_INVALID_DATA` here. Each `Window` block
    adds a window, with no style (`FLASH`) and no frame delay by default;
    `Style` looks up `TransitionStyleNames` in any case. The stock file
    defines 56 groups with 381 windows.

A token fixture runs `getNextToken`, `getNextSubToken`,
`getNextAsciiString` and the scan functions extracted from both trees over 40
lines, and the port reproduces it. On a Steam 1.04 installation all the
ported files parse without error in engine order: `GameData` (10,000
starting cash, a 310 maximum camera height, 30 standard public bones),
water (the afternoon water repeats 32 times) and weather,
96 sciences, 8 player
colors, 4 starting money choices, 248 terrain types, 63 roads, 27 bridges, 5
ranks, 15 player templates, 429 FX lists, 363 weapons, 294 object creation
lists, 182 locomotors, 80 special powers, 11 damage FX, 53 armors and
`DefaultThingTemplate` with its five modules, with spot-checked values (for example `HumanArmor`
takes 200% from `CRUSH`, and `GattlingTankGun` fires every 12 frames).
Loading them in engine order leaves the next name key at 1,461: 177 before
`FXList`, then one per FX list, weapon, object creation list, locomotor
and damage FX (special powers key nothing), and the five default module
tags.
