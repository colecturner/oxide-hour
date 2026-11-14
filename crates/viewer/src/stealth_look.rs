//! How a stealthy drawable looks to the local player, as `StealthUpdate`
//! sets it each frame it is enabled (`StealthUpdate::update`'s drawable
//! part, `Drawable::setStealthLook` and `Drawable::setEffectiveOpacity`):
//!
//! - Its effective opacity is set first, from the look it had: a mine's
//!   is zero; a disguise in transition goes from full to none at its half
//!   point and back; anything else pulses between its stealth opacity and
//!   full, `0.5 + sin(phase) * 0.5` of the way, the phase starting at a
//!   client random value in [0, pi) and gaining 0.2 a frame.
//! - Then its look (`calcStealthedStatusForPlayer`): seen by its allies
//!   (and by an observer) at the module's `FriendlyOpacityMin` while
//!   stealthed; invisible to anyone else (the fog hides it); as normal
//!   when not stealthed, detected or effectively dead. A new look resets
//!   the stealth opacity, so the opacity follows a frame later.
//!
//! A drawable below full opacity is drawn translucent
//! (`RTS3DScene::flushTranslucentObjects`). The detected looks' heat
//! vision (`m_secondMaterialPassOpacity`) is not drawn.

use iron_dunes_data::module::{ModuleData, StealthUpdateModuleData};
use iron_dunes_logic::module::{ModuleKind, ModuleState};
use iron_dunes_logic::object::{NewObjectContext, ObjectId, ObjectList, OBJECT_STATUS_DESTROYED};
use iron_dunes_logic::player::Relationship;
use std::collections::HashMap;

/// `OBJECT_STATUS_STEALTHED` and `OBJECT_STATUS_DETECTED`.
const OBJECT_STATUS_STEALTHED: u128 = 1 << 16;
const OBJECT_STATUS_DETECTED: u128 = 1 << 17;

/// `StealthLookType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    None,
    VisibleFriendly,
    DisguisedEnemy,
    VisibleDetected,
    VisibleFriendlyDetected,
    Invisible,
}

/// One drawable's stealth state.
#[derive(Debug, Clone, Copy)]
struct Drawn {
    look: Look,
    /// `m_stealthOpacity` and `m_effectiveStealthOpacity`.
    stealth_opacity: f32,
    effective: f32,
    /// `m_pulsePhase`.
    phase: f32,
}

/// The stealthy drawables' looks.
#[derive(Debug, Default)]
pub struct StealthLooks {
    drawn: HashMap<ObjectId, Drawn>,
}

/// `GameClientRandomValueReal(0, PI)`, standing in as a fixed value of
/// the object's id so that a group's pulses do not beat together.
fn first_phase(id: ObjectId) -> f32 {
    let h = id.wrapping_mul(0x9e37_79b9);
    (h >> 8) as f32 / (1u32 << 24) as f32 * std::f32::consts::PI
}

/// `calcStealthedStatusForPlayer`, with `player` `None` for an observer.
pub fn look(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    data: &StealthUpdateModuleData,
    disguised: bool,
    player: Option<usize>,
) -> Look {
    let o = &list.objects[object];
    if o.effectively_dead || o.status & OBJECT_STATUS_STEALTHED == 0 {
        return Look::None;
    }
    // Observers are friends to everyone.
    let allies = player
        .is_none_or(|p| crate::fog::team_relationship(ctx, o.team, p) == Relationship::Allies);
    if data.team_disguised {
        return if !allies && disguised {
            Look::DisguisedEnemy
        } else {
            Look::None
        };
    }
    match (o.status & OBJECT_STATUS_DETECTED != 0, allies) {
        (true, true) => Look::VisibleFriendlyDetected,
        (true, false) => Look::VisibleDetected,
        (false, true) => Look::VisibleFriendly,
        (false, false) => Look::Invisible,
    }
}

impl StealthLooks {
    pub fn new() -> Self {
        Self::default()
    }

    /// The effective opacity of the drawable of `id`.
    pub fn opacity(&self, id: ObjectId) -> f32 {
        self.drawn.get(&id).map_or(1.0, |d| d.effective)
    }

    /// One logic frame of every enabled `StealthUpdate`'s drawable part,
    /// for `player` (`None` for an observer).
    pub fn update(&mut self, list: &ObjectList, ctx: &NewObjectContext<'_>, player: Option<usize>) {
        let mine = crate::fog::kind_bit("MINE");
        self.drawn.retain(|id, _| {
            list.find(*id)
                .is_some_and(|i| list.objects[i].status & OBJECT_STATUS_DESTROYED == 0)
        });
        for &index in &list.registered {
            let o = &list.objects[index];
            if o.status & OBJECT_STATUS_DESTROYED != 0 {
                continue;
            }
            let template = &ctx.things.templates[o.template];
            for m in &o.modules {
                let ModuleState::Stealth {
                    enabled,
                    disguised,
                    disguise_transition_frames,
                    transitioning_to_disguise,
                    ..
                } = &m.state
                else {
                    continue;
                };
                let ModuleKind::Behavior(i) = m.kind else {
                    continue;
                };
                let ModuleData::StealthUpdate(data) =
                    &ctx.things.module_data[template.behavior_modules[i].data].data
                else {
                    continue;
                };
                if !enabled {
                    continue;
                }
                let d = self.drawn.entry(o.id).or_insert(Drawn {
                    look: Look::None,
                    stealth_opacity: 1.0,
                    effective: 1.0,
                    phase: first_phase(o.id),
                });
                if template.kind_of & mine != 0 {
                    set_effective(d, 0.0, Some(0.0));
                } else if *disguise_transition_frames > 0 {
                    let total = if *transitioning_to_disguise {
                        data.disguise_transition_frames
                    } else {
                        data.disguise_reveal_transition_frames
                    };
                    let factor = 1.0 - *disguise_transition_frames as f32 / total as f32;
                    let opacity = (1.0 - factor * 2.0).abs();
                    set_effective(d, opacity, Some(if opacity < 1.0 { 0.0 } else { 1.0 }));
                } else {
                    set_effective(d, 0.5 + d.phase.sin() * 0.5, None);
                    d.phase += 0.2;
                }
                let new = look(list, ctx, index, data, *disguised, player);
                set_look(d, new, data, *disguised);
            }
        }
    }
}

/// `Drawable::setEffectiveOpacity`.
fn set_effective(d: &mut Drawn, pulse: f32, explicit: Option<f32>) {
    if let Some(e) = explicit {
        d.stealth_opacity = e.clamp(0.0, 1.0);
    }
    let pf = pulse.clamp(0.0, 1.0);
    d.effective = d.stealth_opacity + (1.0 - d.stealth_opacity) * pf;
}

/// `Drawable::setStealthLook`'s stealth opacity: a disguised friend's is
/// driven by its disguise.
fn set_look(d: &mut Drawn, look: Look, data: &StealthUpdateModuleData, disguised: bool) {
    if look == d.look {
        return;
    }
    d.stealth_opacity = 1.0;
    if matches!(look, Look::VisibleFriendly | Look::VisibleFriendlyDetected) && !disguised {
        d.stealth_opacity = data.friendly_opacity_min;
    }
    d.look = look;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_friendly_stealthed_drawable_pulses_from_its_opacity_a_frame_late() {
        let data = StealthUpdateModuleData::default();
        let mut d = Drawn {
            look: Look::None,
            stealth_opacity: 1.0,
            effective: 1.0,
            phase: 0.0,
        };
        set_effective(&mut d, 0.5, None);
        set_look(&mut d, Look::VisibleFriendly, &data, false);
        assert_eq!(d.effective, 1.0);
        set_effective(&mut d, 0.0, None);
        assert_eq!(d.effective, 0.5);
        set_effective(&mut d, 0.5, None);
        assert_eq!(d.effective, 0.75);
        set_look(&mut d, Look::None, &data, false);
        set_effective(&mut d, 0.0, None);
        assert_eq!(d.effective, 1.0);
    }
}
