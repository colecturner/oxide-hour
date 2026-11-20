# Client rendering

How the client draws the game. None of this changes logic CRCs. Many entries
are deliberate departures (closed-form texture mappers, per-logic-frame
animation).

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

### Note 373

Scorch marks clamp their light as the community build does.
Client only (replay CRCs are unaffected): EA's
`BaseHeightMapRenderObjClass::updateScorches`
(`reference/ea-BaseHeightMap.cpp:1936-1945`) packs ambient plus
half the diffuse of the first terrain light, times 255, unclamped
into `B | G << 8 | R << 16`. On a map whose light passes 255, a
channel carries into its neighbour's bits and the scorch marks turn
blue (ShockWave's Homeland Alliance packs to `[57, 40, 232]`).
`decals::scorch_shade` follows the community build instead
(`W3DScorch::updateScorches`, the screenshot oracle's 0x474ad0): it
takes `(ambient + diffuse) * 0.5` and clamps each channel to [0, 1]
before packing. Tracks keep EA's shade (`decals::terrain_shade`).

### Note 393

Fluff is client-only below a High static LOD.
Outside a multiplayer session, `startNewGame`'s `forceFluffToProp`
is the machine's static LOD below High (or Custom without
volumetric shadows). Removable fluff (lamps, benches, drums, signs)
then becomes client props, not logic objects
(`reference/ea-GameLogic.cpp:1764-1778`, `:1862-1871`). The oracle
runs below High: MD_USA01 has 122 fewer logic objects than a
High-LOD start. `mission-crcs` defaults to the oracle's LOD, and
`--high-lod` keeps the fluff. The campaign runner
(`run_campaign_game`) keeps High as before.

### Note 407

W3D files load from Data/English/Art/W3D first.
`GameFileClass::Set_Name` (`W3DFileSystem.cpp:170-188`) tries
`Data/<language>/Art/W3D/<file>` before `Art/W3D/<file>`. The port
looked only in Art/W3D, so ShockWave's combat bike rider
(UITer_Local_A5 from W3DEnglishZH.big) lost its animation and its
PARA_MAN bone came from the base pose, which misplaced a paradropped
bike under its chute. The language is fixed to English, like the
viewer's. sw15craft a6-dogsofwar-2v2 7581 -> 11131.

### Note 414

Tree events start as client-only FxEvents.
Retail calls `TheTerrainVisual->unitMoved` and
`removeTreesForConstruction` directly from the logic. The port records
them as client-only FxEvents (`TerrainObjectMoved`,
`ClearedForConstruction`) at the same call sites, with no RNG draw and
no state change, so CRCs are unchanged.

### Note 415

The tree buffer steps toppling once per logic frame.
Retail steps toppling trees at draw time, guarded by
`m_lastFrameUpdated`. The viewer's tree buffer consumes the events and
steps once per logic frame; the two match at one draw per frame. Tree
darkening from the shroud (`m_isDarkened`) is not ported, and
audio-render does not play the CrushTree and TreeBounce sounds.

### Note 416

A bunker buster killing itself plays CrashThroughBunkerFX; rally
markers draw retail's models.
`BunkerBusterBehavior::update` plays CrashThroughBunkerFX when frame %
`CrashThroughBunkerFXFrequency` == 1 while MISSILE_KILLING_SELF is set.
Play mode draws rally line and waypoint nodes with W3DWaypointBuffer's
SCMNode model and the rally point with the ControlBar's
RallyPointMarker (SCMRally, looping, DownwindAngle, local player
colour). The rings and post remain the fallback when the models do not
load.

### Note 432

A particle system template with no Priority is the lowest priority.
`ParticleSystemInfo` starts `m_priority` at PARTICLE_PRIORITY_LOWEST
(`ParticleSys.cpp:730`); the viewer defaulted to NONE, which the minimum
priority refuses. Six ShockWave templates lack the line (ERA tank-struck
smoke and sparks among them); no stock template does.

### Note 437

Linear offset texture mappers scroll in closed form (departure).
Retail's `LinearOffsetTextureMapperClass` accumulates the offset per
draw from `WW3D::Get_Sync_Time()` deltas (33 ms a drawn frame). The
viewer computes it in f64 from `logic_frame * 33 ms`, so a paused
game holds the scroll and the phase does not depend on how often a
mesh was drawn. Treads scroll with movement as note 446 describes.

### Note 445

Grid and edge texture mappers run in closed form (departure).
Retail's mappers live in the shared mesh model's vertex materials and
advance per draw from `WW3D::Get_Sync_Time()` since the prototype was
loaded; the port computes them in closed form from `logic_frame * 33
ms` (as note 437), so the phase is counted from the game's start, not
the prototype's load. Texture infos: retail's address modes and mip
switch are state of the shared `TextureClass` read at draw time; the
port reads them when a model is uploaded, so a texture info loaded
later does not change models already uploaded (no stock or ShockWave
texture sets CLAMP_U/V, and NO_LOD only turns mips off, so no game
data shows a difference). W3DTEXTURE_TYPE_BUMPMAP's bump format is
not made (only `BumpEnvTextureMapperClass` reads it; BUMPENV is not
drawn).

### Note 446

Tread scrolling runs once per logic frame (departure).
Tread scrolling runs once per logic frame while the drawable is in
the view's region, where retail's `doDrawModule` runs once per drawn
frame (the same at 30 fps, not at other draw rates). In the pivot
branch retail's middle (unsuffixed TREADS01-04) treads take
`offset_u` uninitialised or left over from the previous tread in the
loop; the port leaves them as they were. Retail applies the override
only on `DX8MeshRendererClass`'s immediate (unsorted) path and clamps
it when the mapper has ClampFix; the port applies it to every tread
part and always wraps (no stock tread mapper seen sets ClampFix;
sorted treads not checked). `isTimeFrozenDebug` is not modelled.

### Note 452

A firestorm plays its particle systems, FX list and scorch.
The port's viewer drew no firestorm.
`FirestormDynamicGeometryInfoUpdate`
(ea-FirestormDynamicGeometryInfoUpdate.cpp) is a client-side module
as well: once the logic's DynamicGeometry has started, the viewer
creates each named ParticleSystem (up to 16) at the object's x,y on
the ground plus ParticleOffsetZ and queues the FXList once. Every
frame each live system's emission volume radius is set to the
object's geometry major radius (`setVolumeSphereRadius` /
`setVolumeCylinderRadius`, which act on sphere and cylinder volumes
only, as retail's do). When `switched_directions` first becomes
true it adds a scorch of ScorchSize with type 0 (SCORCH_1).
Port-only `set_emission_volume_radius` in particles.rs is a
per-system override of the template's radius. Evidence: retail
screenshot comparison, ShockWave s2 (salvage-vs-special, frame
15000) mean SSIM 0.921 -> 0.949, with scorch field and fire
matching the retail crop. Test: a unit test of
`set_emission_volume_radius` (particles.rs).

### Note 455

A China command center shows its radar tower as retail does.
`RadarUpdate::extendRadar` sets RADAR_EXTENDING, and
`RadarUpdate::update` clears it and sets RADAR_UPGRADED once the
extension is complete (ea-RadarUpdate.cpp:74-117). The logic kept
that state (`ModuleState::Radar`) but the viewer never derived
either condition from it, so the radar draw module of
Nuke_ChinaCommandCenter (ModuleTag_02, NBConYard_A2 under
RADAR_UPGRADED) showed a bare pad. Port-only
`animate::radar_conditions` derives both in watch3d's
animate_frame, which play shares. Edge case not modelled: a second
`extendRadar` after completion (a re-applied upgrade) leaves retail
with both RADAR_EXTENDING and RADAR_UPGRADED set, while the derived
state shows only RADAR_UPGRADED. Evidence: 1.04 00-31-22 frame
12000 mean SSIM 0.947 -> 0.954; the tower draws as in retail. Test:
`a_radar_extends_after_its_upgrade_then_shows_upgraded`.

### Note 465

The map's scorch objects join the one deduplicated mark list.
Retail adds a mark for each map object with a scorchType, using its
objectRadius and type (`W3DTerrainVisual::load`, EA
`W3DTerrainVisual.cpp:691`); the community build adds them as
static scorches, which are never evicted. The port follows EA:
`art::map_scorches` reads the marks, `place_map_objects` hands them
to the client with the road points, and the effects lay them before
any scorch the game makes. They go into the one deduplicated list,
where the oldest can be evicted, rather than into the oracle's
separate static list. With fewer than 500 marks the drawing is the
same. Test:
`a_scorch_object_lays_its_radius_and_type_and_others_none`.

### Note 466

Scorch marks draw into the community build's larger buffers.
EA's `updateScorches` fills a buffer of MAX_SCORCH_VERTEX 8194
vertices; the community `W3DScorch` (the build the screenshot
oracle runs) raises it to 32768 vertices and MAX_SCORCH_INDEX to
65535. Its `writeScorchToBuffer` skips a mark with no vertices and
stops at the first mark that does not fit whole. At s2 frame 15000
the 317 marks need 14906 vertices, so the port with EA's cap
dropped the oldest 193 while `addScorch` still kept them; EA 1.04
stops drawing a long battle's older marks the same way. The port
follows the community build (`decals.rs`: the caps and the
whole-mark fit), like the clamped scorch shade already noted. This
is client-only: no logic state changes. Blend, texture, UVs, shade
and geometry were already the same. s2 salvage-vs-special 15000
scores 0.947 -> 0.952. Test: `three_hundred_marks_all_draw`.

### Note 469

Infantry are lit by the time of day's infantry scale.
RTS3DScene::updateFixedLightEnvironments lights KINDOF_INFANTRY
objects with the global lights, each light's diffuse multiplied by
InfantryLight<Morning..Night>Scale for the map's time of day and
capped at 1 (Cap_Absolute_To). The global ambient is 0, as
setTimeOfDay sets it, and the tint is added after the cap. The
fallback scale is 1.5. The script override
(SET_INFANTRY_LIGHTING_OVERRIDE) is not ported. Infantry no longer
draw too dark at night and on snow (k6 0.919 -> 0.928).

### Note 470

Weather draws snow and rain in the client.
The settings come from Weather.ini, then only the Weather blocks of
the map's map.ini (INI_LOAD_CREATE_OVERRIDES). The flakes follow
W3DSnowManager::render's grid, ceiling, wrap and sine sway
(crates/viewer/src/snow.rs); their point-sprite size is
SnowPointSize times viewport height over distance, clamped to the
minimum and maximum, with the alpha shader, white. Departures: the
starting-heights table uses the MSVC rand() from seed 1, drawn for
the base settings and then the map's, because retail's position in
the shared rand() sequence is not reproducible; the clock runs at
33 ms per logic frame instead of WW3D frame time; the flakes are
camera-facing squares sorted with the translucent particles, where
retail draws point sprites after doParticles; SHOW_WEATHER (script
toggle) is not ported. Client only.

### Note 486

Truck landing counts airborne draws only.
calcPhysicsXformWheels and calcPhysicsXformMotorcycle keep
m_framesAirborne per drawable. The port keeps only that counter and
m_framesAirborneCounter, once per draw of a drawable in the view
and not hidden, for a FOUR_WHEELS or MOTORCYCLE locomotor with a
suspension; suspension, pitch and roll are not modelled. As
W3DTruckDraw::doDrawModule does, a landing after more than 3 draws
triggers the dirt dust (size min(1 + framesAirborne/16, 2) times
SIZE_CAP) and plays TruckLandingSound once. Draws per logic frame
follow the port's effects update, so the count may differ from
retail's. Unchecked against the oracle (`audio-render` runs no
effects).

### Note 498

Debris plays FXFinal, minefields and neutron missiles play their FX, and the
pathfinder failover shows in game.
Patch 21a623fb on 50bcaf99: every-frame CRCs match on crafted14 t1-t8 and
sw19craft d1-d8. The logic changes add only FX events, which are not CRC'd.

- `W3DDebrisDraw::doDrawModule` (EA W3DDebrisDraw.cpp:213-259), in the new
  `crates/viewer/src/debris.rs`. The states are INITIAL (ONCE), FLYING (LOOP)
  and FINAL (ONCE, or MANUAL for `STOP`). A debris moves to FINAL once it is
  not `isAboveTerrain` and `m_frames > 3`. It otherwise steps to the next
  state as `isAnimationComplete` reports: a ONCE animation on its last frame,
  or always for a render object that is not an HLod. Entering FINAL with a
  final animation plays `FXFinal` with `doFXPos` at the drawable; a missing
  final animation plays none. A newly set animation does not advance on the
  draw that sets it. Debris is drawn only in the view region, so
  `audio-render --headless` draws none (retail `-headless` draws nothing).
  Windowed, it draws the retail camera's `getAxisAlignedViewRegion` for
  `tools/retail_screenshots.sh`'s 1024x768 window with the control bar showing.
- `GenerateMinefieldBehavior::placeMines` ends with
  `FXList::doFXObj(m_genFX, obj)` (GenerateMinefieldBehavior.cpp:455). The port
  did not play it. It is now `FxCause::MinefieldGenerated`.
- `NeutronMissileSlowDeathBehavior::update` plays
  `doFXPos(m_fxList, ground below missile)` at activation. It is now a logic
  `FxEvent::Fx` (`FxCause::NeutronMissileActivation`), so the audio engine
  hears it. The client's state-driven copy is removed and the scorch stays.
- Community `Pathfinder::forceCleanCells` shows its `TheInGameUI->message`. A
  new `FxEvent::PathfindingFailover { frame }` becomes a `UiNote` shown with
  `GUI:PathfindingCrashPrevented`; without that label it uses the community
  substitute text, with `%u` set to the frame. This replaces note 496's
  stderr-only print.
- `Player::onStructureConstructionComplete` marks the control bar dirty for any
  player's structure. The port's tooltip-repopulate stand-in counts those
  completions.

Audio against the retail AU oracle (port frame = retail + 1; totals exclude
the Amb_*/MigAmbientLoop listener artifacts): ShockWave c6 12000-14000,
windowed, TechnicalBodyfall 11/0 to 11/11, all on retail's frame; stock t7
20000-22000 ExplosionClusterMine 1/0 to 1/1; 1.04 c0031 20000-22000,
headless, ExplosionNeutron 1/0 to 1/1.

### Note 507

A disguised object is drawn as its disguise, in the colour an enemy sees.
Patch: forkCL65.patch (ae879849).

- `StealthUpdate::changeVisualDisguise` swaps a disguised object's drawable for one
  made of the disguise's template, for every viewer. The port's client ran the draw
  modules of the object's own template, so an enemy's bomb truck disguised as a
  dozer still drew as a bomb truck. The logic already tracked the swap
  (`art::drawable_template`, now `pub`; visibility only). The animator, model draw,
  tread and tire tracks and FX bones follow that template.
- The new drawable's indicator colour (StealthUpdate.cpp:1015-1031) depends on the
  viewer: an active viewer (`isPlayerActive`) whose default team is not allied with
  the object's controller sees the disguise's player's colour; everyone else,
  observers included, sees the object's own colour (`watch3d::drawn_house_colour`).
  Night indicator colours are not modelled (`night_color == color`).
- Control bar `markUIDirty` sources (`crate::ui_marks`) now also fire the tooltip
  repopulate on any player's `addScience` (Player.cpp:2576), `Object::onCapture`
  (Object.cpp:4559), the local player's `addUpgrade`/`removeUpgrade`
  (Player.cpp:3075/3141, queued ones too) and `GameLogic::destroyObject` of a local
  special-power object (GameLogic.cpp:4002).
- Render-vs-logic checks (draw_checks): every drawn object runs its drawable
  template's draw modules; a disguised object is drawn in the house colour its
  tooltip names. Scripted run
  `an_enemys_disguised_bomb_truck_is_drawn_as_its_disguise_in_its_colour` (180
  disguised frames; fails without either fix). Coverage field `disguised_drawn`.
- Matches retail, no departure. Client only: no replay or CRC moves.
- Diplo Communicator popup: the port's timeline marks the UI dirty at logic frames
  5971, 6068, 6181 and 6221, and retail's hover began earlier and caught 6068. A
  script click at 6055+2 and shot at 6085+2 shows the popup (diplo SSIM 0.901 to
  0.952). Suggested: move cl64/menu/port.script to those frames.

### Note 510

Propaganda pulse FX each scan; ground-aligned particles at retail size.
Patch: forkCL66.patch (d9f2e948).

- `PropagandaTowerBehavior::doScan` plays `PulseFX` on the tower (`UpgradedPulseFX`
  once the player or object has the upgrade) through `FXList::doFXObj`
  (PropagandaTowerBehavior.cpp:395-481), after the contained-in-a-container
  early-outs and before the targets are listed. The port never played it. The logic
  records `FxEvent::Fx` with `FxCause::PropagandaPulse`; the client applies the
  `doFX` stealth rule. No CRC moves (crafted10 oracles still match).
- A ground-aligned (`IsGroundAligned`) particle quad has its corners at the point
  plus or minus the turned X and Y axes times the size (pointgr.cpp:1205-1235), twice
  a billboard's reach (+-0.5 times the size, pointgr.cpp:1452-1474). The port drew
  them at billboard size. The shader now doubles the reach and mirrors U for them.
  Not modelled: retail's byte-quantised particle angle (sub-degree).
- Retail screenshot SSIM: o8 11700 0.889 to 0.913, o8 11200 0.904 to 0.899, o3 12300
  0.886 to 0.888. Test: `each_scan_plays_the_pulse_and_the_upgraded_one_after_the_upgrade`.

### Note 511

Headlights hidden by day; IR detector ping and beacon particle systems.
Patch: forkCL67.patch (0f0b310c, 1bad5e4c, 3d99b1f7).

- `W3DModelDraw::hideAllHeadlights` hides every sub-object whose full name contains
  `HEADLIGHT`; `setModelState` runs it after `doHideShowSubObjs`, and
  `replaceModelConditionState` sets `m_hideHeadlights` unless the condition has
  `NIGHT` (W3DModelDraw.cpp:1724, 2849-2862, 3174, 3186-3192). The port always drew
  the cones, which showed as long pale fans around China supply trucks. Only model
  draws hide them; debris, fixed draws and named models keep theirs, as their render
  objects never get the call. Retail screenshot SSIM o3 12300: 0.888 to 0.907.
- `StealthDetectorUpdate::update` makes the `IRBrightParticleSysName` or
  `IRParticleSysName` ping, then the `IRBeaconParticleSysName` beacon, attached at
  `IRParticleSysBone` (StealthDetectorUpdate.cpp:356-421), when the detector is not
  shrouded for the local player and, if stealthed, belongs to it. The port played
  only the sound. `FxEvent::DetectorPing` now carries the names and bone; o8 11699
  matches retail's particle dump bit for bit. Not modelled: the per-detected-unit
  `IRGridParticleSysName` (StealthDetectorUpdate.cpp:316-330).
- Client record only; no CRC, RNG or save change (crafted10 oracles still match).
- Tests: `headlights_are_named_in_upper_case`,
  `a_supply_trucks_headlights_show_only_at_night`, and a draw-check rule for
  headlights drawn by day.

### Note 514

Shoreline waves from the map's `.wak` file draw (W3DWaterTracks).
Patch: forkCL68.patch (6a676f85).

- The port follows `WaterTracksRenderSystem`. `loadTracks` reads the map's `.wak`
  (last four characters of the map name replaced): records of a start `Vector2`, an
  end `Vector2` and a `waveType`, then an `Int` count. A record matching a bound track
  (`findTrack`) is skipped, still counts, and the next record is read in its place
  (`goto tryagain`). Each primary wave alternates `flipU`; a type with
  `m_secondWaveTimeOffset` gets a second opposite-flip wave. Types outside 0-4 are
  skipped (retail would index past `waveTypeInfo`).
- `bindTrack` inserts a track before the first of its type (head if none), then every
  bound track restarts at its offset (`SYNC_WAVES`); draw order follows the list.
  `init` travels start to end from `m_waveDistance` back, with truncated
  `m_totalMs` (Ocean 12533 ms, second wave 6267 ms behind).
- `render` draws one two-sided quad per track at the water height under the tail plus
  1.5 (retail leaves `waterHeight` uninitialised off water; the port keeps the last
  one), white with alpha `REAL_TO_INT(waveAlpha*255)`, alpha shader, `wave256`,
  shroud-modulated, right after the water. `flush` draws nothing when
  `TransparentWaterDepth` is 0.
- Departure: retail's `update` adds a fixed 33 ms per drawn water frame; the port adds
  33 ms per logic frame in the client step (and per frame of watch3d), with the
  restart (elapsed >= total) there too. Identical at 30 drawn frames a second; at a
  higher display rate retail's waves would speed up and the port's do not.
- `TerrainLogic::water_height` became `pub`; visibility only, no CRC moves.
- Retail screenshot SSIM s7 12000 (Tournament A beach): 0.859 to 0.927. Open: the
  waves look fainter than retail's (phase, gamma or the water under them).
- Tests: `water_tracks::tests` (cycle and second wave, duplicate-record quirk, list
  order and quad heights, `.wak` path, Tournament A install test: 340 Ocean records,
  680 tracks).

### Note 518

The standing water draws through `m_trapezoidWaterPixelShader`'s sparkle and
noise pass, in the game and the replay view (client only; no checksum
moves). Patch: forkCL69.patch (b8d4e33d).

- Retail's `WaterRenderObjClass::drawTrapezoidWater` uses a ps.1.1 shader:
  water texture times colour, plus `WaterSurfaceBubbles` times `Noise0000`
  (noise on the camera-space position taken back to the world, scaled by
  1/16, moved by `m_riverVOrigin`), times the shroud. Without both textures
  the old path draws.
- `watch3d` (replay viewer, `tools/compare_retail.sh`) drew a flat grey-blue
  placeholder; it now draws the same water, its ripple set from the logic
  frame. This was CL68's lead 1: Tournament A's open sea is (19,49,66)
  against retail's (19,48,66), was (85,98,109). s7 12000 SSIM 0.927 to 0.949.
- Test: `the_standing_waters_sparkle_and_noise_textures_load` (install).

### Note 520

Riders of a portable-structure container are drawn on the container's attach
bone with their own turrets (client only; found in the user's playtest; no
retail screenshot yet). Patch: forkCL71.patch (6269832b).

- Retail's `OverlordContain::isEnclosingContainerFor` is false for the
  portable structure riding an Overlord, Emperor, Helix or (ShockWave)
  Sentinel: the rider stays in the world and its `W3DDependencyModelDraw`
  draws once the container's `W3DOverlordTankDraw`/`TruckDraw`/
  `AircraftDraw` clears the dependency, at the container's drawn
  `AttachToBoneInContainer` bone (else its transform).
- The client skipped every contained object, so the Overlord's Gattling
  cannon, propaganda tower and bunker and the Sentinel's upper anti-air
  cannon (`Spec_SentinelUpperCannon`, TURRET02) were never drawn. watch3d now
  draws riders after their containers (fog follows the container); draw-check
  judges them by the container ("rider drawn without its container").
- Test: `an_overlords_gattling_cannon_is_drawn_on_its_fire_point`.

### Note 521

Particle systems whose texture starts with SMUD are heat haze and draw no
particles, as retail (client only). Patch: forkCL72.patch (f279911d).

- `W3DParticleSystemManager::doParticles` (W3DParticleSys.cpp:166) compares
  the first four bytes of the particle name with `SMUD`, case-sensitive. Such
  a system is a smudge: its particles go to `W3DSmudgeManager` as heat haze,
  and are not drawn as particles otherwise. The port has no heat haze, so it
  draws none (retail on a card without smudge support). They still simulate.
- This fixes the Microwave Tank's white squares: `MicrowaveEmitter`
  (`SMUDGE.tga`, in no archive) fell back to a white texture. The Iron Dragon
  black tree-shadow squares are a separate open issue (not reproduced here).
- Test: `particles::tests::a_smudge_system_draws_nothing_and_loads_no_texture`.

### Note 523

Renderer bind groups keyed by texture number went stale across games (port
bug, client only). Patch: forkCL75.patch (97232d02).

- The window's renderer outlives games, and each game's ModelLibrary numbers
  textures from 0 in first-use order. The sprite and decal bind groups
  (particles, shadow decals, radius cursors, scorches, tracks) were cached
  by number and never dropped, so a second game drew the previous game's
  textures: square tree and infantry shadows, a blob for the Guard cursor,
  white blocky explosions. Retail never reuses its texture pointers.
- `GameTextures` now holds views and groups together (`set` drops the group
  for a number, `clear` empties both) and `Renderer::forget_game_assets`
  runs from `App::reset_game_state`.
- Test: `a_second_game_draws_its_own_textures_under_the_first_games_numbers`.
  Retail decals sample only the top mip; the port's sampler is mipmapped
  (open, small).

### Note 525

The Particle Uplink Cannon's connector bone is searched across all its
models, with the cannon's position as the fallback, not the origin (client
only). Patch: forkCL77.patch (2c5815c4).

- `calculateUpBonePositions` finds `FXConnector` and the fire bones through
  `Drawable::getCurrentClientBonePositions`, which asks each draw module in
  turn. The port stopped at the first module lacking the bone (the cannon's
  first shown model at ALMOST_READY has no FXConnector) and left the
  connector at (0, 0, 0), so the connector beams ran to the map corner.
  Retail starts `m_connectorNodePosition` and `m_laserOriginPosition` at the
  object's position (`onObjectCreated`); an instantly fired cannon reads the
  same before the bones are cached. The outer nodes come from the first
  model that has the first outer bone.
- Test: `every_uplink_cannons_beams_stay_on_its_dish` (all 8 templates in
  stock and ShockWave, every status, plus an instant fire), and the
  draw-check rule "uplink beam end far from its cannon".

### Note 531

Projected decals, missing textures and the surface alpha mode follow retail
(forkCL79).

- Decal shadows (objects and trees) and radius cursors sample only the top
  mip level, clamped. Retail's `W3DProjectedShadowManager` turns mip mapping
  off (`Set_Mip_Mapping(FILTER_TYPE_NONE)`, W3DProjectedShadow.cpp 1508-1511,
  1626-1629, 1771-1774, 1958-1961). The port sampled them with the particle
  sampler, whose coarse levels of `shadow.dds` have grey edges, so a far
  shadow darkened its whole square. `Decal::top_mip` (set by
  `visuals::queue_decal`) selects a sampler clamped to level 0; scorches,
  tracks, roads, shore waves and streaks keep their mips.
- A texture with no file is retail's `MissingTexture` (`Apply_Missing_Texture`):
  every texel `0x7FFF00FF`, half-transparent magenta (`models::MISSING_TEXEL`,
  a 1x1 texture). Before, such models, particles and decals were drawn white.
  Files that exist but do not decode stay untextured and logged.
- The window's surface alpha mode is `Opaque` whenever the driver offers it, as
  a D3D8 swap chain presents, instead of whichever mode the driver lists first.
- Tests: `a_projected_decal_samples_its_textures_top_level_through_its_own_group`,
  `a_texture_no_file_gives_is_retails_missing_texture`,
  `the_window_presents_opaque_whenever_the_driver_offers_it`.
