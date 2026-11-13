//! Sound triggers read from the logic's state after each frame, without
//! changing it:
//! - a weapon's `m_lastFireFrame` advancing means `Weapon::fireWeapon` ran:
//!   `FiringTracker::shotFired` plays its `FireSound` on the shooter (kept
//!   looping for `FireSoundLoopTime` after each shot when that is set) and
//!   the weapon's veterancy `FireFX` sound nuggets play at the shooter;
//! - an object turning effectively dead runs its die modules' sounds
//!   (`FXListDie`, slow death and collapse phases: [`super::death`]),
//!   even when `DestroyDie` removed it in the same frame;
//! - a projectile (a `DumbProjectileBehavior` or `MissileAIUpdate` with a
//!   detonation weapon) leaving the world detonated: its weapon's
//!   `ProjectileDetonationFX` sound nuggets play where it was;
//! - each object's ambient sound for its body damage state
//!   (`Drawable::startAmbientSound` with `getAmbientSoundByDamage`).

use super::bank::AudioRandom;
use super::death::{self, Dying};
use iron_dunes_data::fx_list::{FxListStore, FxNugget};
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

/// A projectile in flight: its detonation weapon, veterancy and position.
#[derive(Debug, Clone, Copy)]
struct Flight {
    weapon: u32,
    veterancy: usize,
    at: [f32; 3],
}

#[derive(Default)]
pub struct Tracker {
    /// Each live object's weapons: template and last fire frame per slot.
    fired: HashMap<ObjectId, [Option<(u32, u32)>; 3]>,
    /// Each live object's slot, controlling player and die modules' state.
    dying: HashMap<ObjectId, (usize, usize, Dying)>,
    /// The client's picks where the logic's are not kept.
    rng: Option<AudioRandom>,
    /// `FiringTracker::m_frameToStopLoopingSound` per object.
    loop_stop: HashMap<ObjectId, u32>,
    flights: HashMap<ObjectId, Flight>,
}

fn fx_sounds(fx_lists: &FxListStore, key: Option<u32>, at: [f32; 3], out: &mut Vec<Trigger>) {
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
                    player: None,
                    kind: Kind::OneShot,
                });
            }
        }
    }
}

/// The detonation weapon of a projectile object.
fn detonation_weapon(object: &Object) -> Option<u32> {
    object.modules.iter().find_map(|m| match &m.state {
        ModuleState::DumbProjectile(p) if !p.has_detonated => p.detonation_weapon,
        ModuleState::Ai(ai) => ai.missile.as_ref().and_then(|m| m.detonation_weapon),
        _ => None,
    })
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
        let rng = self
            .rng
            .get_or_insert_with(|| AudioRandom::new(0xdead_50de));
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
                if audible {
                    if !t.fire_sound.is_empty() {
                        out.triggers.push(Trigger {
                            event: t.fire_sound.clone(),
                            at,
                            owner: Some(object.id),
                            player: None,
                            kind,
                        });
                    }
                    let vet = object.veterancy_level.min(t.fire_fxs.len() - 1);
                    fx_sounds(ctx.fx_lists, t.fire_fxs[vet], at, &mut out.triggers);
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
            let player = super::filter::controlling_player(ctx, object.team);
            let now_dying = Dying::of(object);
            let before = self
                .dying
                .insert(object.id, (index, player, now_dying.clone()));
            if let (Some((_, _, before)), true) = (before, audible) {
                let mut sounds = death::Sounds {
                    fx_lists: ctx.fx_lists,
                    out: &mut out.triggers,
                    rng,
                };
                if !before.dead && now_dying.dead {
                    death::on_die(&mut sounds, object, player, &now_dying, ctx);
                } else if before.dead {
                    death::phases(&mut sounds, object, player, &before, &now_dying, ctx);
                }
            }
            if let Some(weapon) = detonation_weapon(object) {
                let veterancy = object.veterancy_level;
                self.flights.insert(
                    object.id,
                    Flight {
                        weapon,
                        veterancy,
                        at,
                    },
                );
            }
            if audible {
                if let Some(event) = ambient_for(object, ctx) {
                    out.ambients.push((object.id, event, at));
                }
            }
        }
        for (&id, flight) in &self.flights {
            if seen.contains_key(&id) || !audible {
                continue;
            }
            if let Some(t) = ctx.weapons.get(flight.weapon) {
                let vet = flight.veterancy.min(t.projectile_detonate_fxs.len() - 1);
                fx_sounds(
                    ctx.fx_lists,
                    t.projectile_detonate_fxs[vet],
                    flight.at,
                    &mut out.triggers,
                );
            }
        }
        // Objects that left the world: one that died this frame (its slot
        // keeps `effectively_dead`, its template, position and status) runs
        // its die modules; a slow death ends with its final phase. Sold and
        // deleted objects never died and make no sound.
        for (id, (slot, player, before)) in &self.dying {
            if seen.contains_key(id) || !audible {
                continue;
            }
            let Some(object) = list.objects.get(*slot) else {
                continue;
            };
            let mut sounds = death::Sounds {
                fx_lists: ctx.fx_lists,
                out: &mut out.triggers,
                rng,
            };
            if !before.dead && object.effectively_dead {
                let gone = Dying {
                    dead: true,
                    modules: Vec::new(),
                };
                death::on_die(&mut sounds, object, *player, &gone, ctx);
            } else if before.dead {
                death::destroyed(&mut sounds, object, *player, before, now, ctx);
            }
        }
        out.gone = self
            .fired
            .keys()
            .filter(|id| !seen.contains_key(id))
            .copied()
            .collect();
        self.fired.retain(|id, _| seen.contains_key(id));
        self.dying.retain(|id, _| seen.contains_key(id));
        self.loop_stop.retain(|id, _| seen.contains_key(id));
        self.flights.retain(|id, _| seen.contains_key(id));
        out
    }
}
