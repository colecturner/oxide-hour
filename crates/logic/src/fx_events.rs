//! A record, for the client, of the effects the logic asks for: where
//! retail's logic calls into `FXList`, `ObjectCreationList` and the
//! client, the port notes the call and the choices it made (the death
//! type, the slow death's and collapse's picks among their lists, burst or
//! delay). Recording reads the state and draws nothing, so the simulation
//! is the same with or without a reader.
//!
//! [`crate::object::ObjectList::fx_events`] holds the events of the last
//! [`crate::frame::update_frame`] (it is emptied when the frame begins);
//! a client takes them after each frame.

use crate::object::ObjectId;
use iron_dunes_core::name_key::NameKey;
use iron_dunes_data::thing::{ThingTemplate, AUDIO_FIELD_NAMES};

/// Why an effect played.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxCause {
    /// `FXListDie::onDie`'s `DeathFX`.
    FxListDie,
    /// Not in retail: the port's secret unit arrives ([`crate::kaiju`]).
    KaijuSummon,
    /// `InstantDeathBehavior::onDie`'s pick among its `FX`.
    InstantDeath,
    /// `SlowDeathBehavior::doPhaseStuff` for an `SDPHASE_*` index
    /// (`INITIAL`, `MIDPOINT`, `FINAL`).
    SlowDeath { phase: usize },
    /// `StructureCollapseUpdate::doPhaseStuff` for an `SCPHASE_*` index
    /// (`INITIAL`, `DELAY`, `BURST`, `FINAL`).
    StructureCollapse { phase: usize },
    /// `ToppleUpdate`'s `ToppleFX` as it starts to fall
    /// (`applyTopplingForce`), or its `BounceFX` on a bounce (`update`).
    Topple,
    /// `JetSlowDeathBehavior::onDie`'s `FXOnGroundDeath` for a jet killed
    /// on the ground.
    JetGroundDeath,
    /// `JetSlowDeathBehavior`'s initial, secondary, hit-ground and final
    /// blow-up lists. The client draws these from the slow death's state
    /// already; the event carries their sounds.
    JetSlowDeath,
    /// `HelicopterSlowDeathBehavior`'s blade (`doFXPos` at the blade
    /// bone), hit-ground and final blow-up lists. The client draws these
    /// from the slow death's state already; the event carries their sounds.
    HelicopterSlowDeath,
    /// `BunkerBusterBehavior::update`'s `CrashThroughBunkerFX` on a missile
    /// killing itself, every `CrashThroughBunkerFXFrequency` frames.
    BunkerBusterCrash,
    /// `MissileLauncherBuildingUpdate::switchToState`'s door FX
    /// (`DoorOpeningFX` .. `DoorClosedFX`) at the building's position.
    MissileLauncherDoor,
    /// `BunkerBusterBehavior::onDie`'s `DetonationFX`, on the victim (or
    /// the missile when it aimed at no object).
    BunkerBusterDetonation,
    /// `CrateCollide::onCollide`'s `ExecuteFX` on the picker, once the crate
    /// was used up.
    CrateExecute,
    /// `GenerateMinefieldBehavior::placeMines`' `GenerationFX` on the
    /// object, after its mines are placed.
    MinefieldGenerated,
    /// `NeutronMissileSlowDeathBehavior::update`'s `FXList` on the ground
    /// below the missile, as the slow death activates.
    NeutronMissileActivation,
    /// `PropagandaTowerBehavior::doScan`'s `PulseFX` (or `UpgradedPulseFX`)
    /// on the tower, each scan. The client skips it for another player's
    /// tower that is stealthed and undetected, or rides a stealthed,
    /// undetected Overlord.
    PropagandaPulse,
}

/// The sounds a logic module holds a handle to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HeldSound {
    /// `JetAIUpdate::m_afterburnerSound`.
    Afterburner,
    /// `DozerAIUpdate::m_buildingSound`.
    Building,
    /// `BattlePlanUpdate`'s current plan's unpack sound.
    BattlePlanUnpack,
    /// `BattlePlanUpdate`'s current plan's pack sound.
    BattlePlanPack,
    /// `BattlePlanUpdate::m_searchAndDestroyIdle`.
    BattlePlanIdle,
    /// `JetSlowDeathBehavior::m_deathLoopSound`.
    JetDeathLoop,
    /// `SpecialAbilityUpdate::m_prepSoundLoop`.
    SpecialAbilityPrep,
    /// `HelicopterSlowDeathBehavior::m_deathSound` (`SoundDeathLoop`).
    HelicopterDeathLoop,
    /// `MissileLauncherBuildingUpdate::m_openIdleAudio` (`DoorOpenIdleAudio`).
    MissileLauncherOpenIdle,
}

/// The colour of a [`FxEvent::Flash`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FlashColour {
    /// `flashAsSelected()` with no colour: white, or the object's house
    /// colour with `SelectionFlashHouseColor`, saturated by
    /// `SelectionFlashSaturationFactor`.
    Selection,
    /// An explicit white (the defector's last flash).
    White,
    /// `object`'s indicator colour, saturated by
    /// `SelectionFlashSaturationFactor` (a building capture flashes in the
    /// capturer's colour).
    HouseOf(ObjectId),
}

/// One call the logic made toward the client.
#[derive(Debug, Clone, PartialEq)]
pub enum FxEvent {
    /// `Object::onDie` began for `object` with `DamageInfo::m_deathType`
    /// `death_type` (an index into `DEATH_NAMES`).
    Death {
        object: ObjectId,
        template: usize,
        death_type: usize,
        position: [f32; 3],
        player: usize,
    },
    /// `FXList::doFXObj` (`primary` set: the effect is the primary's, at
    /// its position and orientation, and owned by its player) or
    /// `FXList::doFXPos` (`primary` `None`).
    Fx {
        fx: NameKey,
        cause: FxCause,
        position: [f32; 3],
        orientation: f32,
        primary: Option<ObjectId>,
        /// The primary's controlling player.
        player: Option<usize>,
        /// The index picked among the phase's lists.
        index: usize,
    },
    /// `ObjectCreationList::create` from a death phase.
    Ocl {
        ocl: Option<NameKey>,
        cause: FxCause,
        primary: ObjectId,
        index: usize,
    },
    /// `createAndFireTempWeapon` from a slow death phase.
    PhaseWeapon {
        weapon: NameKey,
        cause: FxCause,
        primary: ObjectId,
        index: usize,
    },
    /// `WeaponTemplate::fireWeaponTemplate` past its range checks: the
    /// firer's drawable is handed its `FireFX`, or for a projectile's
    /// detonation its `ProjectileDetonationFX`, for its veterancy
    /// (`handleWeaponFireFX`, else `doFXPos`). The suspension of FX after
    /// a weapon's reload (`getSuspendFXFrame`) is not ported.
    WeaponFx {
        weapon: NameKey,
        fx: Option<NameKey>,
        source: ObjectId,
        slot: usize,
        source_position: [f32; 3],
        /// The victim's geometry centre, or the target position.
        target: [f32; 3],
        projectile_detonation: bool,
        /// The firer is stealthed and neither detected nor disguised, not a
        /// mine, and the weapon does not `PlayFXWhenStealthed`: a viewer
        /// other than its controller gets no FX (`handled = TRUE`).
        hidden_when_stealthed: bool,
        /// The firer's controlling player (`isLocallyControlled`).
        player: usize,
    },
    /// `LaserUpdate::initLaser` for a laser object the logic made
    /// (`Weapon::createLaser`, `AssistedTargetingUpdate::makeFeedbackLaser`):
    /// the start follows `parent`'s `bone` (its position when the name is
    /// empty) on the client; the end is fixed (the end position is given).
    Laser {
        laser: ObjectId,
        parent: ObjectId,
        start: [f32; 3],
        end: [f32; 3],
        bone: Vec<u8>,
    },
    /// `TransitionDamageFX::onBodyDamageStateChange`'s `FXList` slot `slot`
    /// of the new damage state `state`, played (`doFXPos`) at `local` in
    /// the object's space (`convertBonePosToWorldPos`). `local` is
    /// `getLocalEffectPos`'s answer where the logic works it out (a random
    /// bone's pick from the logic stream, or a fixed place); `None` for a
    /// named bone, which the client finds on the pristine model.
    TransitionFx {
        object: ObjectId,
        /// The object's position, for the list's sounds.
        position: [f32; 3],
        fx: NameKey,
        state: usize,
        slot: usize,
        local: Option<[f32; 3]>,
    },
    /// The same for a `ParticleSystem` slot: the system starts at `local`
    /// on the object, attached to it, until the body leaves `state`.
    TransitionParticles {
        object: ObjectId,
        state: usize,
        slot: usize,
        local: Option<[f32; 3]>,
    },
    /// `GenericObjectCreationNugget::doStuffToObj`'s `ParticleSystem`: a
    /// system of that template is made (`createParticleSystem`) and
    /// attached to the object the nugget created (`attachToObject`).
    OclParticles { object: ObjectId, system: Vec<u8> },
    /// `ActiveBody::doDamageFX` (from `attemptDamage` and
    /// `attemptHealing`): `object`'s `DamageFX` `damage_fx` for
    /// `damage_type` (after `m_damageFXOverride`), `amount` the damage
    /// dealt, from `source` at `source_veterancy`. The client keeps the
    /// throttle (`m_lastDamageFXDone`, `m_nextDamageFXTime`) and plays
    /// the list.
    DamageFx {
        object: ObjectId,
        damage_fx: NameKey,
        damage_type: usize,
        amount: f32,
        source: Option<ObjectId>,
        source_veterancy: Option<usize>,
        /// The victim's position and controlling player as the list is
        /// played (`doFXObj`), for a victim the logic destroys later in
        /// the same frame.
        position: [f32; 3],
        player: usize,
    },
    /// `InGameUI::addFloatingText` of `GUI:AddCash` with `amount` at
    /// `position`, in `color` (a `Color`, ARGB). `only_for`: the source is
    /// stealthed and undetected, so only a local player in control of it
    /// is shown the text (`isLocallyControlled`). `jitter`: the half
    /// extents of the `GameClientRandomValue` offsets a structure's
    /// deposit takes on the client (`AutoDepositUpdate`).
    FloatingCash {
        amount: i32,
        position: [f32; 3],
        color: u32,
        only_for: Option<usize>,
        jitter: [f32; 2],
    },
    /// A `TheAudio->addAudioEvent` the logic makes itself (a template's
    /// sound such as `SoundMoveStart`, `SoundEnter` or `VoiceCreated`):
    /// `event`, following `object` (`setObjectID`) or at `position`
    /// (`setPosition`), with `player` as `setPlayerIndex` gives it.
    Sound {
        event: Vec<u8>,
        object: Option<ObjectId>,
        position: Option<[f32; 3]>,
        player: Option<usize>,
    },
    /// `GenericObjectCreationNugget`'s `setBounceSound`: `object`'s
    /// physics bounces with `event` (`m_bounceSound`, never saved).
    BounceSound { object: ObjectId, event: Vec<u8> },
    /// `PhysicsBehavior::update`: `object` was airborne last frame, is not
    /// now and is not immune to falling damage; `doBounceSound` plays its
    /// bounce sound, if it has one, following it.
    Landed { object: ObjectId },
    /// An `AudioEventRTS` a logic module keeps and stops by its handle
    /// (`JetAIUpdate::m_afterburnerSound`, `DozerAIUpdate::m_buildingSound`):
    /// `holder`'s sound `slot` plays `event` following `object`. With
    /// `unless_playing` it is only requested when the held one does not
    /// play (`isCurrentlyPlaying`); otherwise the handle is replaced.
    HeldSoundStart {
        holder: ObjectId,
        slot: HeldSound,
        event: Vec<u8>,
        object: ObjectId,
        unless_playing: bool,
    },
    /// `removeAudioEvent` of `holder`'s held sound `slot`.
    HeldSoundStop { holder: ObjectId, slot: HeldSound },
    /// `Drawable::flashAsSelected` on `object`'s drawable: a four-frame
    /// tint in `colour`.
    Flash {
        object: ObjectId,
        colour: FlashColour,
    },
    /// `addAudioEvent` of a `MiscAudio` field's sound (`UnitPromoted`)
    /// following `object`; with `only_for` set, only a local player in
    /// control of the object hears it (a stealthed, undetected object).
    MiscSound {
        field: &'static str,
        object: ObjectId,
        only_for: Option<usize>,
    },
    /// `addAudioEvent` of a `MiscAudio` field's sound that follows no
    /// object: at `position` (`setPosition`), or without one a sound
    /// with `player` as `setPlayerIndex` gives it (the radar's online
    /// and offline sounds).
    MiscSoundAt {
        field: &'static str,
        position: Option<[f32; 3]>,
        player: Option<usize>,
    },
    /// Community `Pathfinder::forceCleanCells`' `TheInGameUI->message`:
    /// the switch to the crash-fixed pathfinding at `frame`, shown to
    /// every player.
    PathfindingFailover { frame: u32 },
    /// `addAudioEvent` of `event` following `object`, made only when
    /// `object.isLocallyControlled()`: heard only by a local player who is
    /// `controller`.
    ControlledSound {
        event: Vec<u8>,
        object: ObjectId,
        controller: usize,
    },
    /// `StealthDetectorUpdate::update`'s IR ping `event` on its detector
    /// `object`: the local player hears it only while the detector is not
    /// shrouded for them and, when the detector is stealthed
    /// (`stealthed_owner` its controlling player), only as its owner.
    /// The same check gates its IR particle systems (`systems`: the
    /// bright or plain ping, then the beacon, as named), made at the
    /// detector's pristine `bone` (or `{-1.66, 5.5, 15}`) and attached to
    /// it; `event` is empty without a ping sound.
    DetectorPing {
        object: ObjectId,
        event: Vec<u8>,
        stealthed_owner: Option<usize>,
        systems: Vec<Vec<u8>>,
        bone: Vec<u8>,
    },
    /// `SpecialPowerModule::aboutToDoSpecialPower`: a special power of
    /// `power_type` (a [`SPECIAL_POWER_NAMES`] index) triggered by an
    /// object of `team`, controlled by `player`. The client raises the
    /// superweapon-launched EVA message for its local player (own, ally
    /// or enemy).
    ///
    /// [`SPECIAL_POWER_NAMES`]: iron_dunes_data::special_power::SPECIAL_POWER_NAMES
    SuperweaponLaunched {
        power_type: usize,
        player: usize,
        team: usize,
    },
    /// `StealthDetectorUpdate::update` found `target`, a stealthed
    /// non-ally of `detector_player`'s detector, not yet detected: the
    /// detecting and the revealed player's clients give their feedback
    /// (`tryEvent` or `createEvent` on the radar, the discovered or
    /// neutralized sound and the stealth's EVA event). `mine_like`: a
    /// `MINE`, `BOOBY_TRAP` or `DEMOTRAP`.
    StealthRevealed {
        target: ObjectId,
        position: [f32; 3],
        detector_player: usize,
        target_player: usize,
        mine_like: bool,
        /// `getEnemyDetectionEvaEvent` and `getOwnDetectionEvaEvent`.
        enemy_eva: Option<usize>,
        own_eva: Option<usize>,
    },
    /// A turret's `friend_turnTowardsAngle` / `friend_turnTowardsPitch`
    /// turned by its rate this frame (`m_playRotSound` /
    /// `m_playPitchSound` set). A marker the turret's update folds into
    /// [`FxEvent::TurretSound`]; the client never sees it.
    TurretTurned { object: ObjectId, slot: usize },
    /// `TurretAI::updateTurretAI` ran its state machine: `turned` is
    /// whether the turret turned this frame, `hold` whether its sound
    /// flags were kept from the last run (`m_firesWhileTurning` and the
    /// continuous fire frame still ahead). The flags are then
    /// `turned || (hold && last run's flags)`; set, the client starts the
    /// owner's `TurretMoveLoop` unless it plays (`startRotOrPitchSound`),
    /// clear, it stops it (`stopRotOrPitchSound`).
    TurretSound {
        object: ObjectId,
        slot: usize,
        turned: bool,
        hold: bool,
    },
    /// `GameClient::notifyTerrainObjectMoved`, from
    /// `setTriggerAreaFlagsForChangeInPosition`: an infantry or vehicle that
    /// is not immobile changed its integer position, at `position` facing
    /// `orientation`. The terrain's tree buffer topples or pushes aside the
    /// trees within `radius` (its geometry's major radius, a box's smaller
    /// one) plus a tree's (`W3DTreeBuffer::unitMoved`).
    TerrainObjectMoved {
        object: ObjectId,
        position: [f32; 3],
        orientation: f32,
        radius: f32,
        crusher_level: u8,
    },
    /// `Object::attemptDamage`'s call of `Radar::tryUnderAttackEvent`,
    /// before its local-player and radar tests: `object` (of `template`,
    /// on `team`, controlled by `player`) at `position` took actual
    /// damage, neither penalty nor healing, from a source not its
    /// controlling player's. In the order the damage was dealt.
    UnderAttack {
        object: ObjectId,
        template: usize,
        team: usize,
        player: usize,
        position: [f32; 3],
    },
    /// `BuildAssistant::clearRemovableForConstruction`'s
    /// `removeTreesAndPropsForConstruction`: the terrain's trees on the
    /// site of a structure with `geometry` at `position` turned `angle`
    /// are removed (`W3DTreeBuffer::removeTreesForConstruction`).
    ClearedForConstruction {
        position: [f32; 3],
        geometry: iron_dunes_data::thing::GeometryInfo,
        angle: f32,
    },
}

/// A template's `DynamicAudioEventRTS` field by its INI name
/// (`iron_dunes_data::thing::AUDIO_FIELD_NAMES`): the event, or `None` for
/// an empty field or `NoSound`.
pub fn template_sound<'a>(thing: &'a ThingTemplate, field: &str) -> Option<&'a [u8]> {
    let index = AUDIO_FIELD_NAMES.iter().position(|&f| f == field)?;
    thing.audio[index].as_deref().filter(|e| !e.is_empty())
}

/// `ThingTemplate::getPerUnitSound`: the template's `PerUnitSounds`
/// entry `name`, or `None` for a missing or empty one.
pub fn per_unit_sound<'a>(thing: &'a ThingTemplate, name: &[u8]) -> Option<&'a [u8]> {
    thing
        .per_unit_sounds
        .get(name)
        .map(Vec::as_slice)
        .filter(|e| !e.is_empty())
}

/// The frame's events. Not game state: it never compares unequal, so
/// state comparisons (and checkpoints) ignore it.
#[derive(Debug, Clone, Default)]
pub struct FxEvents(pub Vec<FxEvent>);

impl PartialEq for FxEvents {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl FxEvents {
    pub fn push(&mut self, event: FxEvent) {
        self.0.push(event);
    }

    /// `OpenContain::doLoadSound` / `doUnloadSound`: `event` following
    /// `object`, at most once a frame for that object (the container's
    /// `m_lastLoadSoundFrame` / `m_lastUnloadSoundFrame`, which the
    /// recorded frame stands in for).
    pub fn object_sound_once_a_frame(&mut self, event: &[u8], object: ObjectId) {
        if event.is_empty() {
            return;
        }
        let already = self.0.iter().any(|e| {
            matches!(e, FxEvent::Sound { event: e, object: Some(o), .. }
                if *o == object && e.as_slice() == event)
        });
        if !already {
            self.push(FxEvent::Sound {
                event: event.to_vec(),
                object: Some(object),
                position: None,
                player: None,
            });
        }
    }

    /// `addAudioEvent` of `thing`'s `field` sound following `object`
    /// (`setObjectID`), when the field names one.
    pub fn object_sound(&mut self, thing: &ThingTemplate, field: &str, object: ObjectId) {
        if let Some(event) = template_sound(thing, field) {
            self.push(FxEvent::Sound {
                event: event.to_vec(),
                object: Some(object),
                position: None,
                player: None,
            });
        }
    }

    /// `addAudioEvent` of `thing`'s per-unit sound `name`
    /// (`getPerUnitSound`) following `object`, when the template has one.
    pub fn object_per_unit_sound(&mut self, thing: &ThingTemplate, name: &[u8], object: ObjectId) {
        if let Some(event) = per_unit_sound(thing, name) {
            self.push(FxEvent::Sound {
                event: event.to_vec(),
                object: Some(object),
                position: None,
                player: None,
            });
        }
    }

    /// Takes the events recorded so far.
    pub fn drain(&mut self) -> Vec<FxEvent> {
        std::mem::take(&mut self.0)
    }

    pub fn iter(&self) -> std::slice::Iter<'_, FxEvent> {
        self.0.iter()
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `DamageInfoInput::m_damageFXOverride`: `object`'s `doDamageFX`
    /// records from `from` on show `damage_type`.
    pub(crate) fn override_damage_fx_type(
        &mut self,
        from: usize,
        object: ObjectId,
        damage_type: usize,
    ) {
        for event in self.0.iter_mut().skip(from) {
            if let FxEvent::DamageFx {
                object: o,
                damage_type: t,
                ..
            } = event
            {
                if *o == object {
                    *t = damage_type;
                }
            }
        }
    }
}

/// Notes `FXList::doFXObj(fx, object)`: at the object, as its player's.
/// `doFXObj` plays nothing for a primary shrouded for the local player
/// (`getShroudedStatus > OBJECTSHROUD_PARTIAL_CLEAR`, FXList.cpp:820),
/// and an object touching no partition cell is shrouded for every player:
/// one made this frame, whose cells wait for the partition's next update
/// (a rocket buggy's debris, dying as it is made, plays no
/// `FX_RocketBuggyAirDeathGroundPart`). The client judges the rest of the
/// status for its own player.
pub(crate) fn record_fx_obj(
    list: &mut crate::object::ObjectList,
    ctx: &crate::object::NewObjectContext<'_>,
    fx: Option<NameKey>,
    cause: FxCause,
    object: usize,
    index: usize,
) {
    let Some(fx) = fx else {
        return;
    };
    if crate::partition::is_off_partition_cells(list, ctx, object) {
        return;
    }
    let player = crate::upgrade::controlling_player(list, ctx, object);
    let o = &list.objects[object];
    let event = FxEvent::Fx {
        fx,
        cause,
        position: o.position,
        orientation: o.orientation,
        primary: Some(o.id),
        player: Some(player),
        index,
    };
    list.fx_events.push(event);
}

/// Notes `initLaser(parent, .., start, end, bone)` for the logic's laser
/// object `laser`.
pub(crate) fn record_laser(
    list: &mut crate::object::ObjectList,
    laser: usize,
    parent: usize,
    start: [f32; 3],
    end: [f32; 3],
    bone: &[u8],
) {
    let event = FxEvent::Laser {
        laser: list.objects[laser].id,
        parent: list.objects[parent].id,
        start,
        end,
        bone: bone.to_vec(),
    };
    list.fx_events.push(event);
}

/// Notes `FXList::doFXPos(fx, position)`.
pub(crate) fn record_fx_pos(
    list: &mut crate::object::ObjectList,
    fx: Option<NameKey>,
    cause: FxCause,
    position: [f32; 3],
    orientation: f32,
    index: usize,
) {
    let Some(fx) = fx else {
        return;
    };
    list.fx_events.push(FxEvent::Fx {
        fx,
        cause,
        position,
        orientation,
        primary: None,
        player: None,
        index,
    });
}
