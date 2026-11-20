//! Sound triggers after each logic frame, without changing its state:
//! - the logic's record of the effects it asked for
//!   ([`oxide_hour_logic::fx_events`]): every `FXList::doFXObj` and
//!   `doFXPos` of a death (`FXListDie`, `InstantDeathBehavior`, the slow
//!   death and structure collapse phases, with the death type and list
//!   the logic chose) and every weapon's `FireFX` or
//!   `ProjectileDetonationFX` (`fireWeaponTemplate`) plays its sound
//!   nuggets;
//! - a weapon's `m_lastFireFrame` advancing means `Weapon::fireWeapon` ran:
//!   `FiringTracker::shotFired` plays its `FireSound` on the shooter (kept
//!   looping for `FireSoundLoopTime` after each shot when that is set);
//! - each object's ambient sound for its body damage state
//!   (`Drawable::startAmbientSound` with `getAmbientSoundByDamage`).

use oxide_hour_data::fx_list::{FxListStore, FxNugget};
use oxide_hour_logic::fx_events::FxEvent;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{NewObjectContext, Object, ObjectId, ObjectList};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Fire and forget.
    OneShot,
    /// A weapon's looping fire sound (`FireSoundLoopTime`): start it if
    /// `fresh` (the tracker's stop frame was 0) or it no longer plays.
    FireLoop { fresh: bool },
}

/// A sound the frame asks for: an event name, where, and the object it
/// follows.
#[derive(Debug, Clone, PartialEq)]
pub struct Trigger {
    pub event: Vec<u8>,
    pub at: [f32; 3],
    pub owner: Option<ObjectId>,
    /// `AudioEventRTS::m_playerIndex` for a sound without an owner
    /// object (`SoundFXNugget::doFXObj` sets the primary's player).
    pub player: Option<usize>,
    pub kind: Kind,
    /// The shroud test of the FX list that made it, if any.
    pub gate: FxGate,
}

/// `FXList::doFXPos`'s and `doFXObj`'s test for the local player, made
/// before any nugget plays: a list played at a position is skipped unless
/// its cell is `CELLSHROUD_CLEAR`, one played on an object unless the
/// object is no worse than `OBJECTSHROUD_PARTIAL_CLEAR`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxGate {
    /// Not from an FX list.
    None,
    /// `doFXPos` at the trigger's position.
    Pos,
    /// `doFXObj` on the object.
    Obj(ObjectId),
    /// `doFXPos`, played only when the local player is this one (a
    /// stealthed firer's fire FX).
    OnlyFor(usize),
}

/// What a frame changed.
#[derive(Debug, Default)]
pub struct FrameSounds {
    pub triggers: Vec<Trigger>,
    /// Objects whose looping fire sound ran past `FireSoundLoopTime`.
    pub fire_loops_ended: Vec<ObjectId>,
    /// Every live object with an ambient sound: the event for its damage
    /// state (`None` when that state has none), its position, and whether
    /// it was made this frame after the level began (its drawable's
    /// constructor then tries the sound from the origin, where it stands
    /// before the object is placed).
    pub ambients: Vec<AmbientState>,
    /// Objects that left the world this frame.
    pub gone: Vec<ObjectId>,
    /// The local player's client sounds for logic events (radar, unit
    /// responses, upgrades) and EVA's speech, with a local player set.
    pub notices: Vec<super::eva::Notice>,
    pub speech: Option<Vec<u8>>,
    /// `TurretAI::updateTurretAI`'s sound call per turret: its owner's
    /// `TurretMoveLoop` (`None` without one) to start unless it plays
    /// (`true`), or to stop (`false`), at the owner's position.
    pub turret_loops: Vec<TurretLoop>,
    /// The logic's held sounds, started or stopped, in order.
    pub held: Vec<Held>,
    /// `MiscAudio` sounds: the field, the object followed (at its
    /// position) and the only player to hear it, if any.
    pub misc: Vec<(&'static str, ObjectId, [f32; 3], Option<usize>)>,
    /// `MiscAudio` sounds that follow no object: the field, its position
    /// (none for a 2D sound) and its player index.
    pub misc_at: Vec<MiscAt>,
    /// Stealth detectors' IR pings: the event, the detector, its position
    /// and, while it is stealthed, its owner (the only player to hear it).
    pub pings: Vec<OwnedSound>,
    /// Sounds made only for the local player in control of their object:
    /// the event, the object, its position and its controlling player.
    pub controlled: Vec<(Vec<u8>, ObjectId, [f32; 3], usize)>,
}

/// An object's ambient sound for the frame: the object, the event (`None`
/// for a state without one), its position and whether it was just made.
pub type AmbientState = (ObjectId, Option<Vec<u8>>, [f32; 3], bool);

/// A `MiscAudio` field heard at a position (or 2D) with a player index.
pub type MiscAt = (&'static str, Option<[f32; 3]>, Option<usize>);

/// An event following an object, at its position, with a player it is
/// restricted to.
pub type OwnedSound = (Vec<u8>, ObjectId, [f32; 3], Option<usize>);

/// A held sound's start (`Some` event, followed object, position and
/// whether only to start when it does not play) or stop (`None`).
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub holder: ObjectId,
    pub slot: oxide_hour_logic::fx_events::HeldSound,
    pub start: Option<(Vec<u8>, ObjectId, [f32; 3], bool)>,
}

/// A turret's `startRotOrPitchSound` (`start`) or `stopRotOrPitchSound`.
#[derive(Debug, Clone, PartialEq)]
pub struct TurretLoop {
    pub owner: ObjectId,
    pub slot: usize,
    pub event: Option<Vec<u8>>,
    pub at: [f32; 3],
    pub start: bool,
}

/// `SoundAmbient`, `SoundAmbientDamaged`, `SoundAmbientReallyDamaged` and
/// `SoundAmbientRubble` in `AUDIO_FIELD_NAMES`.
const AMBIENT_FIELDS: [usize; 4] = [20, 21, 22, 23];
/// `BODY_PRISTINE` and `BODY_RUBBLE`.
const BODY_PRISTINE: u8 = 0;
const BODY_RUBBLE: u8 = 3;

#[derive(Default)]
pub struct Tracker {
    /// Each live object's weapons: template and last fire frame per slot.
    fired: HashMap<ObjectId, [Option<(u32, u32)>; 3]>,
    /// `FiringTracker::m_frameToStopLoopingSound` per object.
    loop_stop: HashMap<ObjectId, u32>,
    /// Each turret's `m_playRotSound || m_playPitchSound`.
    turret_flags: HashMap<(ObjectId, usize), bool>,
    /// `ActiveBody::m_lastDamageFXDone` and `m_nextDamageFXTime` per
    /// object, as the effects keep them.
    damage_fx_throttle: HashMap<ObjectId, (usize, u32)>,
    /// `PhysicsBehavior::m_bounceSound` per object.
    bounce_sounds: HashMap<ObjectId, Vec<u8>>,
    /// Missiles seen armed (`MissileAIUpdate::m_isArmed`).
    armed: HashMap<ObjectId, ()>,
    /// Whether a frame has been observed: the objects of the first are the
    /// level's own.
    observed: bool,
    /// Each object's position at the end of the last frame observed, for
    /// a sound the logic asked for on an object it then destroyed in the
    /// same frame.
    last_positions: HashMap<ObjectId, [f32; 3]>,
}

/// `ActiveBody::doDamageFX`'s list, played (`doFXObj`) at the victim with
/// its controlling player, behind the body's throttle. A victim the logic
/// destroyed later in the frame still plays it: retail's `doDamageFX` runs
/// before the end-of-frame destroy, at the victim's position and for its
/// player then, so both come from the record; the shroud test of a victim
/// gone from the list is its cell's.
#[allow(clippy::too_many_arguments)]
fn damage_fx_sounds(
    events: &[FxEvent],
    store: &oxide_hour_data::damage_fx::DamageFxStore,
    throttle: &mut HashMap<ObjectId, (usize, u32)>,
    frame: u32,
    fx_lists: &FxListStore,
    present: &dyn Fn(ObjectId) -> bool,
    audible: bool,
    out: &mut Vec<Trigger>,
) {
    for event in events {
        let FxEvent::DamageFx {
            object,
            position,
            player,
            ..
        } = *event
        else {
            continue;
        };
        let fx = crate::effects::damage_fx_list(store, throttle, event, frame);
        let (Some(fx), true) = (fx, audible) else {
            continue;
        };
        let gate = if present(object) {
            FxGate::Obj(object)
        } else {
            FxGate::Pos
        };
        fx_sounds(fx_lists, Some(fx), position, Some(player), gate, out);
    }
}

/// The sound nuggets of an FX list (`SoundFXNugget::doFXObj` with the
/// primary's `player`, `doFXPos` with none) at a position.
pub fn fx_sounds(
    fx_lists: &FxListStore,
    key: Option<u32>,
    at: [f32; 3],
    player: Option<usize>,
    gate: FxGate,
    out: &mut Vec<Trigger>,
) {
    let Some(list) = key.and_then(|k| fx_lists.lists.get(&k)) else {
        return;
    };
    for nugget in &list.nuggets {
        if let FxNugget::Sound(sound) = nugget {
            if !sound.sound_name.is_empty() {
                out.push(Trigger {
                    event: sound.sound_name.clone(),
                    at,
                    owner: None,
                    player,
                    kind: Kind::OneShot,
                    gate,
                });
            }
        }
    }
}

/// The sound nuggets of the FX lists the client played itself at a
/// position (the tree buffer's `ToppleFX` and `BounceFX`, played with
/// `FXList::doFXPos` and no object), each with `doFXPos`'s shroud test.
pub fn client_fx_sounds(fx: &[(u32, [f32; 3])], fx_lists: &FxListStore, out: &mut Vec<Trigger>) {
    for &(key, at) in fx {
        fx_sounds(fx_lists, Some(key), at, None, FxGate::Pos, out);
    }
}

/// The sounds of the effects the logic recorded this frame. `position`
/// gives a live object's position, for a sound that follows its object.
pub fn recorded_sounds(
    events: &[FxEvent],
    fx_lists: &FxListStore,
    position: &dyn Fn(ObjectId) -> Option<[f32; 3]>,
    out: &mut Vec<Trigger>,
) {
    for event in events {
        if let FxEvent::Sound {
            event,
            object,
            position: at,
            player,
        } = event
        {
            // The logic's own `addAudioEvent`: at its object (which it
            // then follows) or at its position.
            if let Some(at) = object.and_then(position).or(*at) {
                out.push(Trigger {
                    event: event.clone(),
                    at,
                    owner: *object,
                    player: *player,
                    kind: Kind::OneShot,
                    gate: FxGate::None,
                });
            }
            continue;
        }
        match *event {
            FxEvent::Fx {
                fx,
                position,
                player,
                primary,
                ..
            } => {
                let gate = primary.map_or(FxGate::Pos, FxGate::Obj);
                fx_sounds(fx_lists, Some(fx), position, player, gate, out)
            }
            // `handleWeaponFireFX` plays the list at the firer's drawable
            // (for a detonation, the projectile).
            // A stealthed firer's list is heard only by its controller
            // (`fireWeaponTemplate`'s "pretend like we did the fx").
            FxEvent::WeaponFx {
                fx,
                source_position,
                hidden_when_stealthed,
                player,
                ..
            } => {
                let gate = if hidden_when_stealthed {
                    FxGate::OnlyFor(player)
                } else {
                    FxGate::Pos
                };
                fx_sounds(fx_lists, fx, source_position, None, gate, out)
            }
            // `TransitionDamageFX`'s `doFXPos`, heard at the object.
            FxEvent::TransitionFx { fx, position, .. } => {
                fx_sounds(fx_lists, Some(fx), position, None, FxGate::Pos, out)
            }
            FxEvent::Death { .. }
            | FxEvent::Ocl { .. }
            | FxEvent::PhaseWeapon { .. }
            | FxEvent::Laser { .. }
            | FxEvent::TransitionParticles { .. }
            | FxEvent::OclParticles { .. }
            // With its throttle, in `Tracker::observe`.
            | FxEvent::DamageFx { .. }
            | FxEvent::FloatingCash { .. }
            | FxEvent::TurretTurned { .. }
            | FxEvent::BounceSound { .. }
            | FxEvent::HeldSoundStart { .. }
            | FxEvent::HeldSoundStop { .. }
            | FxEvent::MiscSound { .. }
            | FxEvent::MiscSoundAt { .. }
            | FxEvent::PathfindingFailover { .. }
            | FxEvent::StealthRevealed { .. }
            | FxEvent::SuperweaponLaunched { .. }
            | FxEvent::DetectorPing { .. }
            | FxEvent::ControlledSound { .. }
            | FxEvent::Landed { .. }
            | FxEvent::TurretSound { .. }
            | FxEvent::TerrainObjectMoved { .. }
            | FxEvent::ClearedForConstruction { .. }
            | FxEvent::UnderAttack { .. }
            | FxEvent::Flash { .. }
            | FxEvent::Sound { .. } => {}
        }
    }
}

/// `Drawable::startAmbientSound`'s choice: the state's sound, else (for
/// damaged states) the pristine one; rubble has only its own.
fn ambient_for(object: &Object, ctx: &NewObjectContext<'_>) -> Option<Option<Vec<u8>>> {
    let audio = &ctx.things.templates[object.template].audio;
    if AMBIENT_FIELDS.iter().all(|&f| audio[f].is_none()) {
        return None;
    }
    let state = object
        .body
        .and_then(|b| match &object.modules.get(b)?.state {
            ModuleState::ActiveBody(body) => Some(body.damage_state),
            _ => None,
        })
        .unwrap_or(BODY_PRISTINE);
    let own = audio[AMBIENT_FIELDS[usize::from(state.min(3))]].clone();
    Some(match own {
        Some(event) => Some(event),
        None if state != BODY_PRISTINE && state != BODY_RUBBLE => audio[AMBIENT_FIELDS[0]].clone(),
        None => None,
    })
}

impl Tracker {
    /// Where a sound the logic asked for on `id` plays: the object's
    /// position, or for one destroyed since, where it was at the end of
    /// the last frame observed.
    fn sound_position(&self, list: &ObjectList, id: ObjectId) -> Option<[f32; 3]> {
        list.find(id)
            .map(|i| list.objects[i].position)
            .or_else(|| self.last_positions.get(&id).copied())
    }

    /// Compares the frame with the last one seen and returns its sounds
    /// (only remembering the state when `audible` is false).
    pub fn observe(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        damage_fxs: Option<&oxide_hour_data::damage_fx::DamageFxStore>,
        audible: bool,
    ) -> FrameSounds {
        let now = ctx.frame.saturating_sub(1);
        let mut out = FrameSounds::default();
        if let Some(store) = damage_fxs {
            damage_fx_sounds(
                &list.fx_events.0,
                store,
                &mut self.damage_fx_throttle,
                ctx.frame,
                ctx.fx_lists,
                &|id| list.find(id).is_some(),
                audible,
                &mut out.triggers,
            );
        }
        if audible {
            // A sound asked for on an object that died later in the frame
            // (a unit that starts to move and is killed) is still
            // requested: retail's audio update runs before the logic
            // destroys the object, so it plays where the object was.
            let position = |id: ObjectId| self.sound_position(list, id);
            recorded_sounds(
                &list.fx_events.0,
                ctx.fx_lists,
                &position,
                &mut out.triggers,
            );
        }
        // `setBounceSound` and `doBounceSound`.
        for event in &list.fx_events.0 {
            match event {
                FxEvent::BounceSound { object, event } => {
                    self.bounce_sounds.insert(*object, event.clone());
                }
                FxEvent::HeldSoundStart {
                    holder,
                    slot,
                    event,
                    object,
                    unless_playing,
                } if audible => {
                    let Some(index) = list.find(*object) else {
                        continue;
                    };
                    let at = list.objects[index].position;
                    out.held.push(Held {
                        holder: *holder,
                        slot: *slot,
                        start: Some((event.clone(), *object, at, *unless_playing)),
                    });
                }
                FxEvent::HeldSoundStop { holder, slot } if audible => {
                    out.held.push(Held {
                        holder: *holder,
                        slot: *slot,
                        start: None,
                    });
                }
                FxEvent::MiscSound {
                    field,
                    object,
                    only_for,
                } if audible => {
                    if let Some(index) = list.find(*object) {
                        let at = list.objects[index].position;
                        out.misc.push((field, *object, at, *only_for));
                    }
                }
                FxEvent::MiscSoundAt {
                    field,
                    position,
                    player,
                } if audible => {
                    out.misc_at.push((field, *position, *player));
                }
                FxEvent::DetectorPing {
                    object,
                    event,
                    stealthed_owner,
                    ..
                } if audible && !event.is_empty() => {
                    if let Some(index) = list.find(*object) {
                        let at = list.objects[index].position;
                        out.pings
                            .push((event.clone(), *object, at, *stealthed_owner));
                    }
                }
                FxEvent::ControlledSound {
                    event,
                    object,
                    controller,
                } if audible => {
                    if let Some(index) = list.find(*object) {
                        let at = list.objects[index].position;
                        out.controlled
                            .push((event.clone(), *object, at, *controller));
                    }
                }
                FxEvent::Landed { object } if audible => {
                    let (Some(event), Some(index)) =
                        (self.bounce_sounds.get(object), list.find(*object))
                    else {
                        continue;
                    };
                    out.triggers.push(Trigger {
                        event: event.clone(),
                        at: list.objects[index].position,
                        owner: Some(*object),
                        player: None,
                        kind: Kind::OneShot,
                        gate: FxGate::None,
                    });
                }
                _ => {}
            }
        }
        // `updateTurretAI`: the flags, cleared unless held, are set by a
        // turn; set, the loop starts unless it plays, else it stops.
        for event in &list.fx_events.0 {
            let FxEvent::TurretSound {
                object,
                slot,
                turned,
                hold,
            } = *event
            else {
                continue;
            };
            let flag = self.turret_flags.entry((object, slot)).or_insert(false);
            *flag = turned || (hold && *flag);
            if !audible {
                continue;
            }
            let Some(index) = list.find(object) else {
                continue;
            };
            let o = &list.objects[index];
            let event = ctx.things.templates[o.template]
                .per_unit_sounds
                .get(&b"TurretMoveLoop"[..])
                .filter(|e| !e.is_empty())
                .cloned();
            out.turret_loops.push(TurretLoop {
                owner: object,
                slot,
                event,
                at: o.position,
                start: *flag,
            });
        }
        let mut seen = HashMap::with_capacity(list.registered.len());
        for &index in &list.registered {
            let object = &list.objects[index];
            seen.insert(object.id, ());
            let created = self.observed && !self.fired.contains_key(&object.id);
            let at = object.position;
            let mut weapons = [None; 3];
            for (slot, weapon) in object.weapon_set.weapons.iter().enumerate() {
                let Some(w) = weapon else { continue };
                weapons[slot] = Some((w.template, w.last_fire_frame));
                let before = self.fired.get(&object.id).and_then(|f| f[slot]);
                let fired = match before {
                    Some((template, frame)) => template == w.template && w.last_fire_frame != frame,
                    None => w.last_fire_frame + 1 >= ctx.frame,
                } && w.last_fire_frame != 0;
                if !fired {
                    continue;
                }
                let Some(t) = ctx.weapons.get(w.template) else {
                    continue;
                };
                // `FiringTracker::shotFired`.
                let kind = if t.fire_sound_loop_time != 0 {
                    let stop = self.loop_stop.entry(object.id).or_insert(0);
                    let fresh = *stop == 0;
                    *stop = w.last_fire_frame + t.fire_sound_loop_time;
                    Kind::FireLoop { fresh }
                } else {
                    self.loop_stop.remove(&object.id);
                    Kind::OneShot
                };
                if audible && !t.fire_sound.is_empty() {
                    out.triggers.push(Trigger {
                        event: t.fire_sound.clone(),
                        at,
                        owner: Some(object.id),
                        player: None,
                        kind,
                        gate: FxGate::None,
                    });
                }
            }
            self.fired.insert(object.id, weapons);
            // `FiringTracker::update`.
            if let Some(stop) = self.loop_stop.get_mut(&object.id) {
                if *stop != 0 && now >= *stop {
                    *stop = 0;
                    out.fire_loops_ended.push(object.id);
                }
            }
            // `MissileAIUpdate::doIgnitionState` arms the missile and
            // plays its `IgnitionFX` (`doFXObj`) on it.
            let armed = object.modules.iter().any(|m| match &m.state {
                ModuleState::Ai(ai) => ai.missile.as_deref().is_some_and(|m| m.is_armed),
                _ => false,
            });
            if armed && self.armed.insert(object.id, ()).is_none() && audible {
                let ignition = ctx.things.templates[object.template]
                    .behavior_modules
                    .iter()
                    .find_map(|n| match &ctx.things.module_data[n.data].data {
                        oxide_hour_data::module::ModuleData::MissileAiUpdate(d) => {
                            Some(d.ignition_fx)
                        }
                        _ => None,
                    })
                    .flatten();
                let player = oxide_hour_logic::client::controlling_player(list, ctx, index);
                let gate = FxGate::Obj(object.id);
                fx_sounds(
                    ctx.fx_lists,
                    ignition,
                    at,
                    Some(player),
                    gate,
                    &mut out.triggers,
                );
            }
            if audible {
                if let Some(event) = ambient_for(object, ctx) {
                    out.ambients.push((object.id, event, at, created));
                }
            }
        }
        out.gone = self
            .fired
            .keys()
            .filter(|id| !seen.contains_key(id))
            .copied()
            .collect();
        self.fired.retain(|id, _| seen.contains_key(id));
        self.loop_stop.retain(|id, _| seen.contains_key(id));
        self.turret_flags.retain(|(id, _), _| seen.contains_key(id));
        // The body's throttle goes with the object, contained or not.
        self.damage_fx_throttle
            .retain(|&id, _| list.find(id).is_some());
        self.bounce_sounds.retain(|&id, _| list.find(id).is_some());
        self.armed.retain(|id, _| seen.contains_key(id));
        self.last_positions.clear();
        self.last_positions.extend(
            list.registered
                .iter()
                .map(|&i| (list.objects[i].id, list.objects[i].position)),
        );
        self.observed = true;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxide_hour_data::fx_list::{FxList, SoundFx};
    use oxide_hour_logic::fx_events::FxCause;

    /// A list played on an object carries `doFXObj`'s test of that object,
    /// one played at a position `doFXPos`'s test of its cell, and a
    /// logic's own sound neither.
    #[test]
    fn fx_list_sounds_carry_their_lists_shroud_test() {
        let mut store = FxListStore::default();
        store.lists.insert(
            7,
            FxList {
                nuggets: vec![FxNugget::Sound(SoundFx {
                    sound_name: b"Boom".to_vec(),
                })],
            },
        );
        let fx = |primary| FxEvent::Fx {
            fx: 7,
            cause: FxCause::FxListDie,
            position: [1.0, 2.0, 3.0],
            orientation: 0.0,
            primary,
            player: None,
            index: 0,
        };
        let events = [
            fx(Some(42)),
            fx(None),
            FxEvent::Sound {
                event: b"Own".to_vec(),
                object: None,
                position: Some([0.0; 3]),
                player: None,
            },
        ];
        let mut out = Vec::new();
        recorded_sounds(&events, &store, &|_| None, &mut out);
        let gates: Vec<_> = out.iter().map(|t| t.gate).collect();
        assert_eq!(gates, [FxGate::Obj(42), FxGate::Pos, FxGate::None]);
    }

    /// `fireWeaponTemplate`: a stealthed, undetected firer's fire list
    /// (a stealthed jet's point-defense laser) is heard only by its
    /// controller; any other firer's is `doFXPos` at its drawable.
    #[test]
    fn a_stealthed_firers_fire_sound_is_only_its_controllers() {
        let mut lists = FxListStore::default();
        lists.lists.insert(
            9,
            FxList {
                nuggets: vec![FxNugget::Sound(SoundFx {
                    sound_name: b"PaladinPointDefenseLaserPulse".to_vec(),
                })],
            },
        );
        let fire = |hidden_when_stealthed| FxEvent::WeaponFx {
            weapon: 1,
            fx: Some(9),
            source: 5,
            slot: 0,
            source_position: [1.0, 2.0, 3.0],
            target: [4.0, 5.0, 6.0],
            projectile_detonation: false,
            hidden_when_stealthed,
            player: 3,
        };
        let mut out = Vec::new();
        recorded_sounds(&[fire(true), fire(false)], &lists, &|_| None, &mut out);
        let got: Vec<_> = out.iter().map(|t| (t.at, t.gate)).collect();
        assert_eq!(
            got,
            [
                ([1.0, 2.0, 3.0], FxGate::OnlyFor(3)),
                ([1.0, 2.0, 3.0], FxGate::Pos),
            ]
        );
    }

    /// `doDamageFX` on a victim the logic destroyed later in the frame
    /// (a combat bike killed by the blow) still requests its list's sound,
    /// at the victim's recorded position for its recorded player, behind
    /// its cell's shroud test; a victim still there keeps its own test.
    #[test]
    fn damage_fx_on_a_victim_destroyed_that_frame_still_sounds() {
        use oxide_hour_data::damage_fx::{DamageFx, DamageFxStore, Dfx};
        let mut lists = FxListStore::default();
        lists.lists.insert(
            7,
            FxList {
                nuggets: vec![FxNugget::Sound(SoundFx {
                    sound_name: b"VehicleImpactLight".to_vec(),
                })],
            },
        );
        let mut damage = DamageFx::default();
        damage.dfx[0][0] = Dfx {
            amount_for_major_fx: 1.0,
            major_fx: Some(7),
            minor_fx: Some(7),
            throttle_time: 10,
        };
        let mut store = DamageFxStore::default();
        store.damage_fxs.insert(3, damage);
        let hit = |object| FxEvent::DamageFx {
            object,
            damage_fx: 3,
            damage_type: 0,
            amount: 5.0,
            source: None,
            source_veterancy: None,
            position: [10.0, 20.0, 1.0],
            player: 4,
        };
        let events = [hit(5), hit(6)];
        let mut throttle = HashMap::new();
        let mut out = Vec::new();
        damage_fx_sounds(
            &events,
            &store,
            &mut throttle,
            100,
            &lists,
            &|id| id == 6,
            true,
            &mut out,
        );
        let got: Vec<_> = out.iter().map(|t| (t.at, t.player, t.gate)).collect();
        assert_eq!(
            got,
            [
                ([10.0, 20.0, 1.0], Some(4), FxGate::Pos),
                ([10.0, 20.0, 1.0], Some(4), FxGate::Obj(6)),
            ]
        );
        // Within the throttle the same type plays nothing.
        let mut again = Vec::new();
        damage_fx_sounds(
            &events[1..],
            &store,
            &mut throttle,
            105,
            &lists,
            &|_| true,
            true,
            &mut again,
        );
        assert!(again.is_empty());
    }

    /// A unit that starts to move (`SoundMoveStart`) and dies in the same
    /// frame is gone from the list, but its sound is still requested where
    /// it last was.
    #[test]
    fn a_sound_on_an_object_destroyed_that_frame_plays_where_it_was() {
        let list = ObjectList::default();
        let mut tracker = Tracker::default();
        tracker.last_positions.insert(5, [1.0, 2.0, 3.0]);
        let events = [FxEvent::Sound {
            event: b"HumveeMoveStart".to_vec(),
            object: Some(5),
            position: None,
            player: None,
        }];
        let mut out = Vec::new();
        let position = |id| tracker.sound_position(&list, id);
        recorded_sounds(&events, &FxListStore::default(), &position, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].at, [1.0, 2.0, 3.0]);
        assert_eq!(out[0].owner, Some(5));
        let mut out = Vec::new();
        recorded_sounds(&events, &FxListStore::default(), &|_| None, &mut out);
        assert!(out.is_empty());
    }

    /// A toppling tree's `ToppleFX` (`FX_ToppleTree`: `CrushTree`) and
    /// `BounceFX` (`FX_OptTreeBounce`: `TreeBounce` and dust) sound at
    /// the tree, behind `doFXPos`'s shroud test, for no player; a list
    /// without a sound nugget or an unknown list sounds nothing.
    #[test]
    fn client_played_tree_lists_sound_at_the_tree() {
        let mut store = FxListStore::default();
        let sound = |name: &[u8]| {
            FxNugget::Sound(SoundFx {
                sound_name: name.to_vec(),
            })
        };
        store.lists.insert(
            1,
            FxList {
                nuggets: vec![sound(b"CrushTree")],
            },
        );
        store.lists.insert(
            2,
            FxList {
                nuggets: vec![sound(b"TreeBounce")],
            },
        );
        store.lists.insert(
            3,
            FxList {
                nuggets: Vec::new(),
            },
        );
        let played = [
            (1, [10.0, 20.0, 5.0]),
            (3, [0.0; 3]),
            (9, [0.0; 3]),
            (2, [11.0, 21.0, 5.0]),
        ];
        let mut out = Vec::new();
        client_fx_sounds(&played, &store, &mut out);
        let got: Vec<_> = out
            .iter()
            .map(|t| (t.event.clone(), t.at, t.gate, t.player, t.owner))
            .collect();
        assert_eq!(
            got,
            [
                (
                    b"CrushTree".to_vec(),
                    [10.0, 20.0, 5.0],
                    FxGate::Pos,
                    None,
                    None
                ),
                (
                    b"TreeBounce".to_vec(),
                    [11.0, 21.0, 5.0],
                    FxGate::Pos,
                    None,
                    None
                ),
            ]
        );
    }
}
