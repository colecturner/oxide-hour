# Port-only: Tectonyx

The secret unit Tectonyx. It has no retail counterpart and needs every player
on Iron Dunes.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

### Note 504

Port-only secret unit: Tectonyx (a deliberate departure with no retail counterpart).
Patch: forkKAIJU.patch (e6dbb169).

- What: a deliberate departure with no retail counterpart. Thirty quick left
  clicks on one spot of bare ground summon Tectonyx, an original kaiju-like
  super-unit (placeholder model: the Overlord's `NVOvrlrd` at `Scale = 2.0`).
  The rule: each click within 12 world units of the run's first and at most
  1.0 s after the previous one. Clicking an object, right-clicking,
  drag-selecting, a control-bar or radar click, or entering a mode resets
  the run (`viewer::input::SummonClicks`).
- Message: `MSG_IRONDUNES_SUMMON_KAIJU = 1990`, carrying one location. It
  sits inside the network range, so it is transferred, recorded and culled
  from playback input like any order. Upstream uses 1900-1903 for debug
  messages (`MessageStream.h:608-615`), and nothing uses 1990. The logic
  dispatches it before the dispatcher's prologue, so it touches no
  selection group.
- Who may send it: the client sends it only when
  `oxide_hour_tools::kaiju::kaiju_armed` allows. That is a skirmish, or a
  LAN game whose shared capabilities (the host's `MSG_GAME_START`
  announcement, ANDed with our own) include `CAP_KAIJU` (bit 5, content
  version 2). A retail peer advertises no capabilities, so its presence
  turns the summon off for the whole game. Campaigns, the General's
  Challenge and replays never offer it.
- What the logic does: it gives each human player one unit per game. The
  unit appears at the nearest free spot (`findPositionAround` from angle 0,
  radius 200, no random draw) to the clicked point, clamped to the map like
  a beacon. It belongs to the sender's default team. The message is
  ignored for an AI, observer, dead or defeated sender, and for a repeat.
  Making the object draws from the logic random stream, as any
  `newObject` does. The arrival effect (`FX_DaisyCutterExplode`) is a
  client FX event and draws nothing.
- Content: `crates/logic/assets/kaiju/Tectonyx.ini` holds only Object,
  Weapon, Locomotor and Armor blocks (`oxide_hour_data::load_unit_ini`,
  read as startup reads them).
  - Its own: 12000 HP, a slow locomotor (Speed 12), CrusherLevel 3, and an
    armor with these damage percentages: DEFAULT 30%, CRUSH 10%, FLAME 20%,
    RADIATION 10%.
  - Two instant weapons, with no projectile and no laser, so no model bone
    reaches the logic: Stomp (220 CRUSH in a radius of 40, range 40) and
    Breath (350 FLAME in a radius of 25, range 220).
  - Every name it uses is the game's own (FX, the model, voices, images).
    It loads cleanly in stock and in ShockWave.
- Parity: a game without a summon is unchanged. No template is added, and
  the logic block stays at version 1 byte for byte. The content is loaded
  only when a frame's command list holds a summon, before that frame runs,
  even if the summon is then ignored. Every driver calls
  `oxide_hour_logic::kaiju::before_frame`: the replay driver and its live
  seat, the three headless loops, the skirmish and LAN `start_game`
  closures, and the LAN frame loop.
  - The stores the context borrows (things, weapons, locomotors, armors)
    are cloned with the new definitions appended after every other. The
    context then borrows the clones from that game's `KaijuCell`, which is
    made before the context.
  - The `GameData` the game started from is never changed, so nothing
    carries into the next game. This replaces the advisor's suggestion of
    dropping the context and calling `GameData::load_ini`, which would mean
    restructuring `start_game`'s closure-driven LAN driver.
  - A summon that reaches dispatch before its frame loaded the content is a
    hard error.
  - The flag records that the load was attempted. A content load that
    stops part way keeps the definitions it read, and the summon is then a
    no-op on every peer alike.
- Snapshots: the port's `CHUNK_IronDunesLogic` goes to version 2 only in a
  game that attempted the load. Version 2 first holds the attempted flag
  and the per-player summoned bits.
  - `snapshot::kaiju_attempted` peeks at that block before a load.
  - `kaiju::ensure_content_for_snapshot` then loads the content with the
    saving game's name key table, taken from the slab (`peek_name_table`).
    So the unit's keys match the state the load restores and the table it
    restores at its end, even when the loading game drew other keys mid
    game, as a rejoiner or a fresh game does.
  - This covers save loads (`save_game::load_logic`), LAN rejoin and desync
    recovery (`LogicSnapshot::restore`, which now carries the game's cell),
    and the replay round-trip diagnostics.
  - Name-key-ordered maps in the sim (`TeamFactory::by_name`, the players'
    `production_*` maps, the armor, locomotor, FX and OCL stores) gain no
    entries from the content that any iteration walks. Neither the logic
    CRC nor xfer writes name key values.
- Replays: a retail replay never holds 1990 and plays as before. A port
  replay with a summon does not play in retail. `craft-replay --kaiju
  FRAME` crafts one (`bot::summon_kaiju`, 150 units east of the bot's
  command center).
- Identity: `build.rs` hashes `crates/*/assets/**` into the sim identity,
  with CRLF as LF for .ini files. So two builds with different unit
  content refuse each other in the lobby, besides the capability bit.
- Not done in this stage:
  - the glb->W3D converter and the original Blender model;
  - the in-memory VFS overlay that serves the model;
  - a headless screenshot of the unit.
  The placeholder uses only retail art, so the overlay has nothing to
  serve yet.
- Tests:
  - `crates/port-tools/tests/kaiju.rs` checks the gating, one unit per
    sender, and that the content never loads without a summon. It checks
    determinism across two runs, and that the next game in the process
    starts clean.
  - The same file checks a save and a running-game snapshot (the rejoin
    and resync path). Each is taken on the summon's frame before its
    message arrives, and again 200 frames after the summon. Each is loaded
    into a game that never summoned, and the CRCs are identical for every
    frame up to 600 frames on, in stock and in ShockWave.
  - `viewer::input` checks the 30-click rule, with resets on a gap, on
    distance and on an object click.
  - The 1.04 corpus is unchanged, 10/10.

Stage 2 (forkKAIJU3, daa3815a): Tectonyx's own model, the built-in art overlay
and the atomic breath. Port-only, with no retail counterpart.
- Tectonyx art is built in. `oxide_hour_formats::vfs` resolves a fixed list of
  game paths (`Art\W3D\IDTectonyx*.w3d`, `Art\Textures\IDTectonyx_{D,E,DH}.tga`,
  case- and separator-blind) to bytes compiled into the program
  (`vfs/builtin.rs`, `Source::Builtin`) before any loose file or archive. The
  list is registered unconditionally for the logic and the viewer. Every name
  starts `IDTect`, so no retail or mod file can be shadowed, and nothing lists
  the files, so directory walks are unchanged. `build.rs` hashes
  `crates/logic/assets/**` into the sim identity, so all peers have the same
  bytes. The beam's own texture `IDTectBeam.tga` (64x256, a gaussian falloff
  with faint streaks, `tools/kaiju_beam_texture.py`) is built in the same way;
  no retail texture is copied.
- The 11 files under `crates/logic/assets/kaiju/` (3,081,168 bytes) are
  committed, never converted at build or run time: `IDTectonyx.w3d`, the
  anims `_IDLA`, `_WLKA`, `_ATKA`, `_ATKB`, `_CHGA`, `_DIEA`, the textures
  `_D`, `_E`, `_DH` and `IDTectBeam.tga`. `oxide-hour-tools glb-to-w3d <glb>
  <out> [name=IDTectonyx] [scale=3.3] [max=1024]` writes them from the
  original `assets/kaiju/tectonyx.glb` (an HTree from the armature, an HLod of
  single-bone skin meshes HOUSECOLOR, SKIN and GLOW with the emissive as an
  additive second pass, uncompressed 30 fps anims, 24-bit RLE TGAs).
  Attack_Breath is split at frame 24 into `_CHGA` (the 800 ms wind-up) and
  `_ATKA`.
- Draw block: idle `_IDLA`; MOVING `_WLKA 56` (distance-covered, so the stride
  follows Speed 12); FIRING_A and BETWEEN_A `_ATKB` (stomp); PREATTACK_B
  `_CHGA`; FIRING_B and BETWEEN_B `_ATKA`; DYING `_DIEA`.
- Breath (`IronDunes_TectonyxBreath`), changing logic content before release,
  so CAP_KAIJU stays at v1: a laser weapon (`LaserName =
  IronDunes_TectonyxBreathBeam`, `LaserBoneName = MouthFX01`), 600
  PARTICLE_BEAM, radius 10, every 5000 ms, range 220, `PreAttackDelay = 800`
  (24 frames, `PER_SHOT`). It was 350 FLAME, radius 25.
  - `PreferredAgainst = PRIMARY INFANTRY` and `SECONDARY VEHICLE` keep
    `chooseBestWeaponForTarget` from treating the pre-attacking breath as not
    ready and firing the stomp out of range (retail does the same for a
    two-weapon unit with a pre-attack secondary). The port's isKindOfMulti
    needs all bits, so the secondary lists VEHICLE only.
  - Mini-nuke finisher: `HistoricBonusCount = 1`, `HistoricBonusRadius = 1`,
    `HistoricBonusTime = 1000`, `HistoricBonusWeapon = IronDunes_TectonyxNuke`
    (the firestorm mechanism of `processHistoricDamage`). The nuke weapon
    throws `IronDunes_TectonyxNukeShell`, the Nuke Cannon shell with no model
    and a straight DumbProjectile path at WeaponSpeed 220, because FireFX and
    FireOCL play at the firer. It detonates with `WeaponFX_NukeCannon` and
    `OCL_RadiationFieldMedium`: 500 EXPLOSION to radius 50 and 150 to radius
    80, `RadiusDamageAffects = ENEMIES NEUTRALS`.
  - The beam object is made at the firer (`Weapon::createLaser`),
    LifetimeUpdate 800 ms (24 frames), retail modules (DestroyDie,
    W3DLaserDraw, LaserUpdate). Three additive beams 4 to 10 wide, R90 G230
    B255 out to R26 G108 B255, `Tile`, ScrollRate -1, TilingScalar 0.15.
    Two retail FX are dropped (WeaponFX_EMPPulseImpact's lens flares and
    ParticleCannonUplink_HitFlare), which washed the screen white; FireFX is
    `FX_AmericaWarFactoryDeathStart`.
  - Seen, not fixed: a summoned Tectonyx did not auto-acquire an enemy placed
    120-170 away in 370 frames, so the test and the fight order the attack;
    the crystal tips render white (texture-side).
- Tests: `crates/port-tools/tests/glb_to_w3d.rs` (synthetic skinned glb),
  `crates/formats/tests/vfs_builtin.rs` (the overlay resolves in any case and
  separator, nothing else resolves, nothing lists, the model and the anims
  parse), and `kaiju.rs::the_breath_winds_up_then_beams_for_its_lifetime`
  (every beam lives 24 frames, preceded by 24 PREATTACK_B frames, the shell
  launches on the first beam's frame, a radiation field appears, two runs are
  CRC-identical; the snapshot test also covers mid wind-up and a live beam).
  All 10 1.04 corpus replays are unchanged.
- Not done: a sustained (multi-pulse) breath, and an emergence animation
  (`IDTectonyx_EMER.w3d`, the inactive mechanism, dirt and rubble FX).

Stage 3 (forkKAIJU4, a4d2d1fd): sustained breath, emergence, combat fixes. Port-only,
with no retail counterpart; the corpus is unchanged.
- Content version 2: the stats changed again (breath, stomp, turn rate, new weapons and
  objects), so `CAP_KAIJU` moved from bit 4 (content version 1, c123) to bit 5. Bit 4
  stays unused, so a build with version 1 content never plays a game with version 2.
- Combat bug fixed: with Rangers near the tanks, the Tectonyx killed its ordered target,
  then stood idle while the tanks shot it. `chooseBestWeaponForTarget` picked the stomp
  (range 40) for the nearest enemy, a Ranger about 130 away, because the stomp was
  PreferredAgainst INFANTRY and won the primary-slot tie (both weapons come to 300 or
  more on HumanArmor), and an acquired target is not closed on. The breath is now
  PRIMARY and PreferredAgainst VEHICLE; the stomp is SECONDARY, preferred against
  nothing, at 150 CRUSH. Not a bug: a Crusader's shell does 18 (60 ARMOR_PIERCING at
  30% against 12000 HP).
- Sustained breath (retail mechanisms only): `ClipSize 3`, `DelayBetweenShots 1000`,
  `ClipReloadTime 5700`, `PreAttackDelay 800` `PER_CLIP`, 200 PARTICLE_BEAM per pulse.
  Three stages, each a laser from MouthFX01 with its own beam object and
  LifetimeUpdate 1000 ms: pulse (inner 3, outer 8), surge (1.6x) and finale (2.5x).
  They chain through `WeaponTemplate::processHistoricDamage`: the breath's bonus
  (count 2, 1.5 s, radius 80) fires the surge on pulse 2, the surge's fires a relay
  (no laser, no projectile, WeaponSpeed 170, so its damage arrives through
  `fireWeaponTemplate`'s delayed damage), the relay's fires the finale, and the
  finale's fires the mini nuke. A bonus weapon must be defined before the weapon that
  uses it, as the bonus is looked up by name. The shell now flies at 170 (was 220).
  Relative to the first pulse at frame F: pulses at F, F+30, F+60; surge from F+30;
  finale from F+60; the shell leaves at F+60 and its field appears by F+95. The relay
  and shell take distance/170 each, so the finale and boom shift with range. Cycle
  about 8.5 s; damage 3 x 200 + 50, plus the nuke's 500/150. No PunchThroughScalar.
- Draw: every ConditionState started as a copy of the default one, including its
  `WaitForStateToFinishIfPossible = TRANS_Breath` (`parseConditionState`), so CHGA
  waited behind ATKA and ATKA restarted on each pulse. Every non-default state now
  waits for `TRANS_None`, a key no state has. A new ATTACKING state (IDLA) stops
  ATTACKING+RELOADING best matching the `MOVING ATTACKING` alias, which played the
  walk on the spot, and more specific aliases were added. TurnRate 40 to 90, since
  retail sets BETWEEN_FIRING_SHOTS while the weapon aims. If the target dies mid-clip,
  the next pulse restarts ATKA, as the retail state logic does. `_CHGA` is 25 frames
  and `_ATKA` 111; `_EMER` is new (91 frames) and added to the built-in VFS.
- Emergence: on summon the unit gets `DISABLED_HELD` for `kaiju::EMERGE_FRAMES = 91`
  (`setDisabledUntil`, which ends by itself), `OBJECT_STATUS_UNSELECTABLE |
  OBJECT_STATUS_MASKED` (as `Object::onContainedBy` gives an enclosed rider) and
  USER_1, which plays EMER once. `kaiju::update` runs after the command list, only in
  games that asked for the content, reads only saved object state, and clears these
  when the hold ends. Effects are retail's, by name, with no RNG: FX_ArtilleryBarrage
  (dirt, debris, SUBTLE shake), FX_AmericaWarFactoryDeathStart (NORMAL shake),
  FX_DamRubble (sound), and seven more barrage bursts at fixed offsets on rise frames
  8-62. FX_StructureCollapse* and the summon's FX_DaisyCutterExplode are dropped.
- Tests: `a_tectonyx_keeps_fighting_with_rangers_beside_the_tanks` (at least 9 pulses
  in 30 s, 3 before), `an_idle_tectonyx_acquires_a_crusader_and_takes_its_fire`,
  `a_tectonyx_comes_up_out_of_the_ground_before_it_can_act` (held, masked and USER_1
  for exactly 91 frames, unhurt; a nearby Crusader is hurt only afterwards), and
  snapshot tests at summon+40 and mid-breath. The vfs_builtin split check compares
  within 1e-5. All 10 1.04 corpus replays are unchanged.

### Note 530

The secret unit Tectonyx has its own command set, creature body, cameos,
sounds and actions (port-only content; no retail behaviour departs).
Patches: forkKAIJU5, forkKAIJU6, forkKAIJU7.

- Summon: thirty clicks on bare ground, in a skirmish or an all-port LAN game
  only. The LAN capability moves to `CAP_KAIJU = 1 << 6` (content version 3,
  bits 4 and 5 retired); every peer must run this build to summon, and a
  retail peer advertises no capabilities, so it never summons.
- Commands (`IronDunes_TectonyxCommandSet`): Atomic Breath (targeted, the full
  three-shot chain, 45 s), Tectonic Stomp (15 s, a 220/80 CRUSH quake in radius
  60/130 that spares allies), Roar (25 s, enemy infantry and vehicles frozen,
  allies enthusiastic and healed for 8 s), Burrow (60 s, digs, travels
  underground and comes up at the target), plus the stock Attack Move, Guard
  and Stop. The powers borrow unused Enums so the retail player gates allow
  them.
- Body: a creature, not a vehicle (KindOf SELECTABLE CAN_ATTACK
  ATTACK_NEEDS_LINE_OF_SIGHT), so hijack, EMP, neutron unmanning, repair and
  the vehicle path-priority yield do not apply. It still crushes (CrusherLevel
  3) and is hit by ground and air weapons.
- While burrowed it is MASKED and NO_ATTACK but not UNSELECTABLE: it stays in
  the selection (and the control bar keeps its buttons) and is only
  untargetable. UNSELECTABLE made the logic squad drop it at the next death
  anywhere, as retail's `GameLogic::deselectObject` rebuilds selections from
  selectable members only.
- Art and sound: its own cameos (IDTectCameos.tga, IDTectImages.ini), 12
  generated sounds (`tools/kaiju_sounds.py`, IDTectAudio.ini), and Stomp and
  Roar animations (`tools/kaiju_actions.py`, played through FIRING_C and
  PREATTACK_C from the powers' shared timers). Strings come from a port table
  behind the CSF.
- Tests: crates/port-tools/tests/kaiju.rs (13), plus the cameo and sound tests
  (need the install). Corpus replays are unchanged.
