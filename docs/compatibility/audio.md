# Audio

Sound events, how the client hears them, and the audio departures.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

### Note 320

f5 456: scripted (logical) sounds draw from the logic random stream.
**Lead:** f5 (Eastern Everglades) diverged at 456 on RandomSeed alone.
Retail logged an extra `GameLogicRandomValue` at
`AudioEventRTS.cpp:343`, from the map's `PLAY_SOUND_EFFECT
ThunderStrikesStereo`. **Cause:** `doPlaySoundEffect`,
`doPlaySoundEffectAt`, `doSoundPlayFromNamed` and `doSpeechPlay` mark
their event logical. `AudioManager::addAudioEvent` then draws from the
logic stream: `generateFilename` draws an index for an AC_RANDOM sound
effect with sounds, and `generatePlayInfo` draws an attack and a decay
where the event has them. EA's 1.04 `addAudioEvent` has the same
early-outs. The port treated these actions as client-only. **Fix:**
`script_engine::logical_audio_draws` builds a per-event list of draw
bounds from the AudioEvent infos. `set_logical_audio` stores it on the
engine. The replay tool and the headless starts call it.
`load_game_data` reads AudioManager::init's ten INIs into a separate
store, so the logic's stores and name keys are unchanged. The four
actions draw. PLAY_SOUND_EFFECT_AT needs a known waypoint and
SOUND_PLAY_NAMED a known unit. Empty, NoSound and unknown events draw
nothing. **Assumption, recorded:** every audio type is on, and no
uninterruptible speech is playing (`getDisallowSpeech`). That matches
the oracle. **Test:**
`script_actions_water_defeat_repair::a_scripted_sound_draws_its_logical_random_values`.
**Result:** f5's first divergence moved from 456 to 36487.

### Note 404

UnitPromoted is not requested for a unit promoted as it is made
(matches the retail audio log).
OCL `InheritsVeterancy` (EA `setVeterancyLevel(v)`, feedback TRUE)
and `VeterancyGainCreate`'s `setMinVeterancyLevel` give no
promotion feedback in the port. The retail oracle never requests
UnitPromoted for an object promoted as it is made. The 12 extras in
ShockWave a7 were ejected pilots and new units, for example 2832,
4202, 3366 and 6014. The community build passes FALSE for the OCL
too. The constructor's production level still gives feedback, as
there is no evidence either way. UnitPromoted requests in a7 frames
3000-14900 went from 48 to 36, as retail has.

### Note 413

FX-list and disabled sounds are judged after the logic frame.
Retail judges the shroud for `FXList::doFXPos` (a cell not clear for
the local player) and `doFXObj` (an object fogged or worse) at the
moment of the call (`ea-FXList.cpp:806-829`). The port records the
sound as an `FxEvent` with its `FxGate` and the client judges it after
the logic frame, with shroud and positions at frame end. The same holds
for the disabled and enabled sounds of `setDisabledUntil` and
`clearDisabled`.

### Note 419

Tree and crate sounds reach the client; play mode hears trees a frame late.
The client's tree buffer hands its ToppleFX (CrushTree) and BounceFX
(TreeBounce) lists to the audio engine behind doFXPos's shroud test;
this supersedes 415's note that audio-render does not play them. Crate
pickups record their ExecuteFX, money, salvage and unit sounds,
sabotage feedback and HijackDriver as client-only FxEvents (no state
change, no draws). Departure: play mode's audio runs before the scene's
tree step, so trees sound one logic frame after retail's; watch3d and
audio-render play them in the frame they happen. Tree darkening is not
ported (retail's `DarkeningFactor` is zero for every stock and ShockWave
tree); `flashAsSelected` for sabotage feedback is not drawn.

### Note 431

Client audio and flashes (departures only).
A sound asked for on an object destroyed later that frame plays at its
last position; quiet 3D sounds are released (mixer cull) and muted ones
culled by volume without VolumeShift; `m_captureFlashPhase` is set only
by the constructor. Logic emits client-only `FxEvent::Flash` (no state
change, no RNG draw). Departure: play mode starts a flash once per logic
frame actually run, so skipped catch-up frames start it too. Unresolved:
ChinookAmbientLoop, retail 30 requests against the port's 6 (a refusal
band just inside MaxRange 600; canPlayNow's shroud test or Limit 2).

### Note 447

A 3D sound's volume follows 1.04's range fade (departure).
A 3D sound's effective volume, which the playing-list cull compares
with MinSampleVolume, follows 1.04's `getEffectiveVolume`
(0x4104b0): with AudioSettings `Use3DSoundRangeVolumeFade` the
volume past MinRange is scaled by `1 - ((d - min) / (max -
min))^e`, e = `3DSoundRangeVolumeFadeExponent`, not EA's released
`min / distance`. The constructor (0x4a389e) sets Yes and 4.0 and
no shipped INI changes them. The fade is computed in double (CRT
pow) from single inputs; the audible gain keeps Miles' min/distance
rolloff. Retail's hooks show ChinookAmbientLoop released by this
cull (0.125 -> 0.010 over 1926-1936); the port now matches 30/30
requests where it matched 6. Tests: viewer mixer
`effective_volume`, game-data audio.

### Note 484

Truck powerslide sound is client-side only.
W3DTruckDraw adds TruckPowerslideSound as m_isPowersliding turns on
(motive, not above terrain, PowerslideSpray made, turning) and
removes it as it turns off; a hidden drawable keeps its state. It
runs in the viewer and `watch3d`, from the drawn state, so
`audio-render`, which runs no effects or view, never asks for it
(RocketBuggyPowerslide 28 vs 0 in a windowed ShockWave c6 run). No
game state is touched.

### Note 501

The radar hears each hit as attemptDamage deals it, and audio-render runs the client's draws.
Patch: forkQB.patch (2 commits on 833db461: 9a84e832, 623269af).

- RedGuard voice (`RedGuardVoiceBaseAttack`, stock crafted t7, 1/0 -> 1/1).
  It is China's `BaseUnderAttack` EVA line (Eva.ini SideSounds), not a unit
  voice. `Object::attemptDamage` ends with `Radar::tryUnderAttackEvent`
  (ea-Object.cpp:1870-1877). Its test is actual damage that is not
  `DAMAGE_PENALTY` or `DAMAGE_HEALING`, from a source whose player mask is
  not the object's, on the local player's object with radar data.
  `tryEvent`'s precedence-mangled distance makes the 10 s suppression
  map-wide, so the first hit of a frame decides the branch. The port's
  client found hits by diffing health between frames in object-list order.
  At t7 20646 a China dozer came before the hit victory structure, which
  retail dealt first. The logic now pushes `FxEvent::UnderAttack` (object,
  template, team, player, position) in damage order, from
  `attempt_damage_reporting`, so the undead and hive paths are covered. The
  client keeps the local-player and radar tests. FX events are not CRC'd.
  Windowed t7 20000-22000 now has `RadarNotifyStructureUnderAttack` and
  `RedGuardVoiceBaseAttack` on retail's frames (EVA speech keeps its usual
  offset). The unit-lost line moves from 20651 to 20694, against retail's
  20705; the speech length comes from the client random pick of the four
  `iredba*` files. Test:
  `jet_slow_death::damage_dealt_is_noted_for_the_radar_in_the_order_dealt`.
- TruckLanding (harness, no play change). CL59 ported `TruckLandingSound`
  in the effects code, but `audio-render` ran no client draws, so neither it
  nor the powerslide could be checked. Windowed, `audio-render` now animates
  the drawables and runs `Effects` for the retail camera's region, with the
  local player's shroud. It starts a second before `--from`, as watch3d
  does, and plays the last draw's truck sounds before the frame's own.
  `--headless` is unchanged. ShockWave crafted c6 12000-14000 (player 2):
  `RocketBuggyLand` 4/0 -> 4/4 and `RocketBuggyPowerslide` 28/0 -> 28/28,
  with the same object ids on retail's frames + 1. No other count changed
  (16 starred rows against CL64's 18). c6 audio-render takes 16 s.
- Starburst (m3 7900): no port bug found. The flashes are
  `FX_DamageTankStruckSmallArms`'s `TankStruckSparks` (`EXSpark02`, 3 per
  burst, a 5-frame life), from `TankDamageFX` on the small-arms hit at 7899.
  Retail's particle dump (`PARTICLES=2 PPOS=6`, target/tmp/qb/m3r/
  particles.txt) shows three sparks at colour 0.6, sizes 8.1/13.0/12.3,
  z 87.0/93.7/97.6. The port's frame (watch3d 7899 = Pos 7900) shows three
  at colour 0.6, sizes 10.3/7.5/10.5, z 86.6/91.2/86.7. Age, count, colour
  and the size and position ranges agree. Only the GameClientRandom draws
  differ: retail's two high sparks clear the turret, and the port's sit
  inside it. That is the same client-random gap CL49 parked.

Checks: every-frame CRCs match on crafted14 t1-t8 and ShockWave sw17craft c6,
Golden 1766. Viewer release tests 373+9, logic release tests all pass,
workspace clippy -D warnings and fmt are clean.
Rerun: target/tmp/qb/au.sh (audio), shot.sh (compare_retail), rep.sh
retail runs used a reflink copy of target/zh-shots, since deleted.

### Note 509

Ambient loops waiting out their delay hold no 3D channel; damage FX sounds for a victim destroyed that frame.
Patch: forkAU5.patch (80ea3248).

- `MilesAudioManager::startNextLoop` re-requests a loop whose next delay is over a
  logic frame, and the first delay of an `addAudioEvent` waits in `m_audioRequests`
  too. A request holds no sample: `SoundManager::canPlayNow` counts
  `m_numPlaying3DSamples` and `killLowestPrioritySoundImmediately` takes only playing
  sounds. When the delay ends, `processRequestList`'s `checkForSample` asks
  `canPlayNow` again: a free sample, a lower-priority sound to take one from, or the
  request is dropped. The port's mixer counted a waiting voice as a channel and a
  victim, so map ambients with `Delay` filled the 3D cap and every other drawable's
  ambient was refused each frame. A waiting voice now holds no channel, is not
  taken and is not range-culled. The `Limit` re-check at the delay's end is not
  modelled.
- `ActiveBody::attemptDamage` calls `doDamageFX` after `onDie`, so a victim killed by
  the blow still plays its `DamageFX` list. `FxEvent::DamageFx` now records the
  victim's position and controlling player when the damage is dealt.
- Known small departure: the shroud test for a structure's damage FX runs at the end
  of the frame in the port and when the damage is dealt in retail, so a structure
  revealed in that frame plays one BuildingDamage early (stock t7 deathvalley:
  134 against 135). The visual DamageFx path in effects/fx.rs has the same
  destroyed-victim gap.
- Client record only; no CRC, RNG or save change. Audio request differences against
  retail (stock t7 20000-22000 windowed): 357 to 19; ShockWave c6 headless 28 to 15.
- Tests: `a_delayed_loop_holds_no_channel_while_it_waits`,
  `damage_fx_on_a_victim_destroyed_that_frame_still_sounds`.

### Note 512

A stealthed firer's sounds are gated as in retail; logic FX and IR pings test last frame's shroud.
Patch: forkAU6.patch (8c08e17f).

- `WeaponTemplate::fireWeaponTemplate` skips `handleWeaponFireFX` when the firer is
  not locally controlled, stealthed, undetected, not disguised, not a mine and the
  weapon is not `PlayFXWhenStealthed`. The visual path applied this; the sound path
  did not, so a stealthed King Raptor's point-defense laser was heard by everyone.
  `FxEvent::WeaponFx` records the status and controlling player as the firer fires.
- `GameLogic::update` runs the partition update after the object updates, so an FX
  list played during them and `StealthDetectorUpdate`'s ping test the shroud as it
  stood after the previous frame. The audio engine keeps the last frame's view and
  gates the logic's lists and pings with it; the tree buffer's lists (client update)
  keep the current view. The ping tests `getShroudedStatus <= PARTIAL_CLEAR` (any
  covered cell clear), not the centre cell.
- `StickyBombUpdate::update` plays the template's `UnitBombPing` sound each second
  (`BombTickTimed` on TNT and timed charges).
- Known small departure: a `doFXObj` primary the logic destroyed later in the same
  frame is still heard (the earlier rule). Retail's cached `m_shroudedness` and its
  invalidation are not modelled (c0031 CargoJetFlambe, t7 2/3).
- Client record only. Audio request differences against retail: stock t7 deathvalley
  windowed 19 to 7; crafted12 r6 u6 real differences 8 to 0.
- Tests: `a_stealthed_firers_fire_sound_is_only_its_controllers`,
  `a_charge_pings_its_unit_bomb_ping_once_a_second`.
