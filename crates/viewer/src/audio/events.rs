//! Sound triggers after each logic frame, without changing its state:
//! - the logic's record of the effects it asked for
//!   ([`iron_dunes_logic::fx_events`]): every `FXList::doFXObj` and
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

use iron_dunes_data::fx_list::{FxListStore, FxNugget};
use iron_dunes_logic::fx_events::FxEvent;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{NewObjectContext, Object, ObjectId, ObjectList};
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
}

/// What a frame changed.
#[derive(Debug, Default)]
pub struct FrameSounds {
    pub triggers: Vec<Trigger>,
    /// Objects whose looping fire sound ran past `FireSoundLoopTime`.
    pub fire_loops_ended: Vec<ObjectId>,
    /// Every live object with an ambient sound: the event for its damage
    /// state (`None` when that state has none) and its position.
    pub ambients: Vec<(ObjectId, Option<Vec<u8>>, [f32; 3])>,
    /// Objects that left the world this frame.
    pub gone: Vec<ObjectId>,
    /// The local player's client sounds for logic events (radar, unit
    /// responses, upgrades) and EVA's speech, with a local player set.
    pub notices: Vec<super::eva::Notice>,
    pub speech: Option<Vec<u8>>,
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
}

/// The sound nuggets of an FX list (`SoundFXNugget::doFXObj` with the
/// primary's `player`, `doFXPos` with none) at a position.
pub fn fx_sounds(
    fx_lists: &FxListStore,
    key: Option<u32>,
    at: [f32; 3],
    player: Option<usize>,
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
                });
            }
        }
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
                });
            }
            continue;
        }
        match *event {
            FxEvent::Fx {
                fx,
                position,
                player,
                ..
            } => fx_sounds(fx_lists, Some(fx), position, player, out),
            // `handleWeaponFireFX` plays the list at the firer's drawable
            // (for a detonation, the projectile).
            FxEvent::WeaponFx {
                fx,
                source_position,
                ..
            } => fx_sounds(fx_lists, fx, source_position, None, out),
            // `TransitionDamageFX`'s `doFXPos`, heard at the object.
            FxEvent::TransitionFx { fx, position, .. } => {
                fx_sounds(fx_lists, Some(fx), position, None, out)
            }
            FxEvent::Death { .. }
            | FxEvent::Ocl { .. }
            | FxEvent::PhaseWeapon { .. }
            | FxEvent::Laser { .. }
            | FxEvent::TransitionParticles { .. }
            | FxEvent::OclParticles { .. }
            // The damage FX's sounds wait for its throttle, which the
            // effects keep (not ported).
            | FxEvent::DamageFx { .. }
            | FxEvent::FloatingCash { .. }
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
    /// Compares the frame with the last one seen and returns its sounds
    /// (only remembering the state when `audible` is false).
    pub fn observe(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        audible: bool,
    ) -> FrameSounds {
        let now = ctx.frame.saturating_sub(1);
        let mut out = FrameSounds::default();
        if audible {
            let position = |id: ObjectId| list.find(id).map(|i| list.objects[i].position);
            recorded_sounds(
                &list.fx_events.0,
                ctx.fx_lists,
                &position,
                &mut out.triggers,
            );
        }
        let mut seen = HashMap::with_capacity(list.registered.len());
        for &index in &list.registered {
            let object = &list.objects[index];
            seen.insert(object.id, ());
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
            if audible {
                if let Some(event) = ambient_for(object, ctx) {
                    out.ambients.push((object.id, event, at));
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
        out
    }
}
