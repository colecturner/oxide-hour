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

/// Why an effect played.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxCause {
    /// `FXListDie::onDie`'s `DeathFX`.
    FxListDie,
    /// `InstantDeathBehavior::onDie`'s pick among its `FX`.
    InstantDeath,
    /// `SlowDeathBehavior::doPhaseStuff` for an `SDPHASE_*` index
    /// (`INITIAL`, `MIDPOINT`, `FINAL`).
    SlowDeath { phase: usize },
    /// `StructureCollapseUpdate::doPhaseStuff` for an `SCPHASE_*` index
    /// (`INITIAL`, `DELAY`, `BURST`, `FINAL`).
    StructureCollapse { phase: usize },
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
    },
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
}

/// Notes `FXList::doFXObj(fx, object)`: at the object, as its player's.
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
