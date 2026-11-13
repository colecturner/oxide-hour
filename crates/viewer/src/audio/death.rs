//! The sounds of dying, read from the logic's state: `Object::onDie` runs
//! the die modules in behavior order, of which these make sound through
//! `FXList` sound nuggets:
//! - `FXListDie::onDie`: its `DeathFX`, by `doFXObj` (owned by the dying
//!   object's player) with `OrientToObject`, else by `doFXPos` (no player);
//! - `SlowDeathBehavior::beginSlowDeath` then `update`: `doPhaseStuff`'s
//!   `INITIAL`, `MIDPOINT` and `FINAL` FX (`doFXObj`) and the phase weapon
//!   (`createAndFireTempWeapon`, whose `FireFX` plays at the object);
//! - `StructureCollapseUpdate::beginStructureCollapse` then `update`:
//!   `INITIAL`, `BURST` or `DELAY`, and `FINAL` FX, `m_fxCount` of each
//!   phase's lists (`doFXPos`).
//!
//! An object destroyed in the frame it died (`DestroyDie`) has left the
//! list by the time the frame ends, but its slot keeps its template,
//! position, status and `effectively_dead`, so its die modules still run
//! here. What the logic does not keep is chosen on the client:
//! - the death type: the one the activated slow death or collapse module
//!   accepts, else `DEATH_NORMAL`;
//! - a phase's pick among several FX lists (`GameLogicRandomValue`, whose
//!   result the logic drops), and burst against delay in a collapse.

use super::bank::AudioRandom;
use super::events::{Kind, Trigger};
use iron_dunes_data::fx_list::{FxListStore, FxNugget};
use iron_dunes_data::module::{
    DieMuxData, ModuleData, SlowDeathBehaviorModuleData, StructureCollapseUpdateModuleData,
    UpgradeMuxData,
};
use iron_dunes_logic::death::StructureCollapseState;
use iron_dunes_logic::module::{ModuleKind, ModuleState};
use iron_dunes_logic::object::{NewObjectContext, Object};

/// `SlowDeathBehavior`'s `SLOW_DEATH_ACTIVATED` and `MIDPOINT_EXECUTED`.
const SLOW_DEATH_ACTIVATED: u32 = 1 << 0;
const MIDPOINT_EXECUTED: u32 = 1 << 1;
/// `SDPHASE_*` and `SCPHASE_*`.
const SD_INITIAL: usize = 0;
const SD_MIDPOINT: usize = 1;
const SD_FINAL: usize = 2;
const SC_INITIAL: usize = 0;
const SC_DELAY: usize = 1;
const SC_BURST: usize = 2;
const SC_FINAL: usize = 3;
/// `DEATH_NORMAL`'s index in `DEATH_NAMES`.
const DEATH_NORMAL: usize = 0;
/// `OBJECT_STATUS_DESTROYED`, which `destroyObject` adds after the death.
const STATUS_DESTROYED: u128 = 1 << 1;

/// A die module's state, by the module's index in the template's behavior
/// list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DyingModule {
    SlowDeath {
        behavior: usize,
        flags: u32,
        destruction_frame: u32,
    },
    Collapse {
        behavior: usize,
        state: StructureCollapseState,
        burst_frame: u32,
    },
}

/// What a frame's death sounds need of an object.
#[derive(Debug, Clone, Default)]
pub struct Dying {
    pub dead: bool,
    pub modules: Vec<DyingModule>,
}

/// The data of the template's behavior module `behavior`.
fn behavior_data<'a>(
    object: &Object,
    ctx: &NewObjectContext<'a>,
    behavior: usize,
) -> Option<&'a ModuleData> {
    let nugget = ctx.things.templates[object.template]
        .behavior_modules
        .get(behavior)?;
    Some(&ctx.things.module_data.get(nugget.data)?.data)
}

/// `SlowDeathBehaviorModuleData` of a slow death module of any kind.
fn slow_death(data: &ModuleData) -> Option<&SlowDeathBehaviorModuleData> {
    Some(match data {
        ModuleData::SlowDeath(d) => d,
        ModuleData::JetSlowDeath(d) => &d.slow_death,
        ModuleData::HelicopterSlowDeath(d) => &d.slow_death,
        ModuleData::BattleBusSlowDeath(d) => &d.slow_death,
        ModuleData::NeutronMissileSlowDeath(d) => &d.slow_death,
        _ => return None,
    })
}

fn collapse(data: &ModuleData) -> Option<&StructureCollapseUpdateModuleData> {
    match data {
        ModuleData::StructureCollapseUpdate(d) => Some(d),
        _ => None,
    }
}

impl Dying {
    pub fn of(object: &Object) -> Self {
        let modules = object
            .modules
            .iter()
            .filter_map(|m| {
                let ModuleKind::Behavior(behavior) = m.kind else {
                    return None;
                };
                match &m.state {
                    ModuleState::SlowDeath(s) => Some(DyingModule::SlowDeath {
                        behavior,
                        flags: s.flags,
                        destruction_frame: s.destruction_frame,
                    }),
                    ModuleState::StructureCollapse(c) => Some(DyingModule::Collapse {
                        behavior,
                        state: c.state,
                        burst_frame: c.burst_frame,
                    }),
                    _ => None,
                }
            })
            .collect();
        Self {
            dead: object.effectively_dead,
            modules,
        }
    }
}

/// Emits the sound nuggets of FX lists as triggers.
pub struct Sounds<'a, 'b> {
    pub fx_lists: &'a FxListStore,
    pub out: &'b mut Vec<Trigger>,
    pub rng: &'b mut AudioRandom,
}

impl Sounds<'_, '_> {
    /// `FXList::doFXObj` (`player` set) or `doFXPos` (`None`): each
    /// `SoundFXNugget` plays its sound at the position.
    pub fn fx(&mut self, key: Option<u32>, at: [f32; 3], player: Option<usize>) {
        let Some(list) = key.and_then(|k| self.fx_lists.lists.get(&k)) else {
            return;
        };
        for nugget in &list.nuggets {
            if let FxNugget::Sound(sound) = nugget {
                if !sound.sound_name.is_empty() {
                    self.out.push(Trigger {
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

    /// One of `lists`, as `GameLogicRandomValue(0, size - 1)` would pick.
    fn one_of(&mut self, lists: &[Option<u32>]) -> Option<Option<u32>> {
        match lists.len() {
            0 => None,
            1 => Some(lists[0]),
            n => Some(lists[self.rng.int(0, n as i32 - 1) as usize]),
        }
    }

    /// `SlowDeathBehavior::doPhaseStuff`'s FX and weapon fire FX.
    fn slow_death_phase(
        &mut self,
        d: &SlowDeathBehaviorModuleData,
        phase: usize,
        object: &Object,
        player: usize,
        ctx: &NewObjectContext<'_>,
    ) {
        if d.mask_of_loaded_effects == 0 {
            return;
        }
        if let Some(fx) = self.one_of(&d.fx[phase]) {
            self.fx(fx, object.position, Some(player));
        }
        if let Some(Some(weapon)) = self.one_of(&d.weapons[phase]) {
            // `createAndFireTempWeapon` from the object at itself:
            // `fireWeaponTemplate` hands the veterancy's `FireFX` to the
            // drawable (`handleWeaponFireFX`), which plays it there.
            if let Some(t) = ctx.weapons.get(weapon) {
                let vet = object
                    .veterancy_level
                    .min(t.fire_fxs.len().saturating_sub(1));
                if let Some(&fx) = t.fire_fxs.get(vet) {
                    self.fx(fx, object.position, None);
                }
            }
        }
    }

    /// `StructureCollapseUpdate::doPhaseStuff`'s FX: `m_fxCount[phase]`
    /// distinct lists (`buildNonDupRandomIndexList`), at the object.
    fn collapse_phase(
        &mut self,
        d: &StructureCollapseUpdateModuleData,
        phase: usize,
        at: [f32; 3],
    ) {
        let lists = &d.fxs[phase];
        let size = lists.len();
        if size == 0 {
            return;
        }
        let count = (d.fx_count[phase] as usize).min(size);
        let mut indices: Vec<usize> = (0..size).collect();
        for i in 0..count {
            let j = self.rng.int(i as i32, size as i32 - 1) as usize;
            indices.swap(i, j);
        }
        for &i in &indices[..count] {
            self.fx(lists[i], at, None);
        }
    }
}

/// `DieMuxData::isDieApplicable` for `death_type`, with the status the
/// object had when it died.
fn applicable(mux: &DieMuxData, object: &Object, death_type: usize) -> bool {
    let status = object.status & !STATUS_DESTROYED;
    mux.death_types & (1 << death_type) != 0
        && mux.veterancy_levels & (1 << object.veterancy_level) != 0
        && (mux.exempt_status == 0 || status & mux.exempt_status == 0)
        && (mux.required_status == 0 || status & mux.required_status == mux.required_status)
}

/// The death type the object's state allows: what the slow death or
/// collapse module that `onDie` began accepts, else `DEATH_NORMAL`.
fn death_type(object: &Object, ctx: &NewObjectContext<'_>, dying: &Dying) -> usize {
    let mut mask = u32::MAX;
    for m in &dying.modules {
        let (behavior, began) = match *m {
            DyingModule::SlowDeath {
                behavior, flags, ..
            } => (behavior, flags & SLOW_DEATH_ACTIVATED != 0),
            DyingModule::Collapse {
                behavior, state, ..
            } => (behavior, state != StructureCollapseState::Standing),
        };
        if !began {
            continue;
        }
        if let Some(data) = behavior_data(object, ctx, behavior) {
            if let Some(d) = slow_death(data) {
                mask &= d.die_mux.death_types;
            } else if let Some(d) = collapse(data) {
                mask &= d.die_mux.death_types;
            }
        }
    }
    if mask & (1 << DEATH_NORMAL) != 0 || mask == 0 {
        DEATH_NORMAL
    } else {
        mask.trailing_zeros() as usize
    }
}

/// `UpgradeMux::isUpgradeActive` and the conflicting upgrades test of
/// `FXListDie::onDie`.
fn upgrade_allows(
    mux: &UpgradeMuxData,
    initially_active: bool,
    object: &Object,
    player: usize,
    ctx: &NewObjectContext<'_>,
) -> bool {
    let mask = |names: &[Vec<u8>]| -> u128 {
        names
            .iter()
            .filter_map(|n| ctx.upgrades.templates.iter().find(|t| &t.name == n))
            .map(iron_dunes_logic::upgrade::template_mask)
            .fold(0, |a, b| a | b)
    };
    let player_mask = ctx
        .players
        .players
        .get(player)
        .map_or(0, |p| p.upgrades_completed);
    let have = object.upgrades_completed | player_mask;
    let activation = mask(&mux.activation_upgrade_names);
    let active = initially_active
        || if mux.requires_all_triggers {
            activation != 0 && have & activation == activation
        } else {
            have & activation != 0
        };
    active && have & mask(&mux.conflicting_upgrade_names) == 0
}

/// `Object::onDie`'s die modules with sound, in behavior order, for an
/// object that turned effectively dead this frame. `dying` is its die
/// modules' state now (empty once destroyed).
pub fn on_die(
    sounds: &mut Sounds<'_, '_>,
    object: &Object,
    player: usize,
    dying: &Dying,
    ctx: &NewObjectContext<'_>,
) {
    let template = &ctx.things.templates[object.template];
    let death = death_type(object, ctx, dying);
    for (behavior, nugget) in template.behavior_modules.iter().enumerate() {
        let Some(entry) = ctx.things.module_data.get(nugget.data) else {
            continue;
        };
        if let ModuleData::FxListDie(d) = &entry.data {
            if upgrade_allows(&d.upgrade_mux, d.initially_active, object, player, ctx)
                && applicable(&d.die.die_mux, object, death)
            {
                let owner = d.orient_to_object.then_some(player);
                sounds.fx(d.default_death_fx, object.position, owner);
            }
            continue;
        }
        // The slow death `onDie` chose and the collapse it began.
        for m in &dying.modules {
            match *m {
                DyingModule::SlowDeath {
                    behavior: b, flags, ..
                } if b == behavior && flags & SLOW_DEATH_ACTIVATED != 0 => {
                    if let Some(d) = slow_death(&entry.data) {
                        sounds.slow_death_phase(d, SD_INITIAL, object, player, ctx);
                    }
                }
                DyingModule::Collapse {
                    behavior: b, state, ..
                } if b == behavior && state != StructureCollapseState::Standing => {
                    if let Some(d) = collapse(&entry.data) {
                        sounds.collapse_phase(d, SC_INITIAL, object.position);
                    }
                }
                _ => {}
            }
        }
    }
}

/// The later phases of a dying object still in the world, from its die
/// modules' state last frame (`before`) and now.
pub fn phases(
    sounds: &mut Sounds<'_, '_>,
    object: &Object,
    player: usize,
    before: &Dying,
    now: &Dying,
    ctx: &NewObjectContext<'_>,
) {
    use StructureCollapseState::{Collapsing, Done, WaitingForCollapseStart};
    for (old, new) in before.modules.iter().zip(&now.modules) {
        match (*old, *new) {
            (
                DyingModule::SlowDeath { flags: was, .. },
                DyingModule::SlowDeath {
                    behavior, flags, ..
                },
            ) => {
                // `update`: the midpoint once past its frame.
                if was & SLOW_DEATH_ACTIVATED != 0
                    && was & MIDPOINT_EXECUTED == 0
                    && flags & MIDPOINT_EXECUTED != 0
                {
                    if let Some(d) = behavior_data(object, ctx, behavior).and_then(slow_death) {
                        sounds.slow_death_phase(d, SD_MIDPOINT, object, player, ctx);
                    }
                }
            }
            (
                DyingModule::Collapse {
                    state: was,
                    burst_frame: was_burst,
                    ..
                },
                DyingModule::Collapse {
                    behavior,
                    state,
                    burst_frame,
                },
            ) => {
                let Some(d) = behavior_data(object, ctx, behavior).and_then(collapse) else {
                    continue;
                };
                let at = object.position;
                // The fall begins with a burst.
                if was == WaitingForCollapseStart && state != WaitingForCollapseStart {
                    sounds.collapse_phase(d, SC_BURST, at);
                }
                // A later burst interval: `GameLogicRandomValue(1,
                // BigBurstFrequency) == 1` picks a burst over a delay.
                if was == Collapsing && burst_frame != was_burst {
                    let big = sounds.rng.int(1, d.big_burst_frequency) == 1;
                    sounds.collapse_phase(d, if big { SC_BURST } else { SC_DELAY }, at);
                }
                if state == Done && was != Done {
                    sounds.collapse_phase(d, SC_FINAL, at);
                }
            }
            _ => {}
        }
    }
}

/// A dying object left the world: a slow death that reached its
/// destruction frame ran its `FINAL` phase first (one snagged in a tree
/// is destroyed before then, without it).
pub fn destroyed(
    sounds: &mut Sounds<'_, '_>,
    object: &Object,
    player: usize,
    before: &Dying,
    frame: u32,
    ctx: &NewObjectContext<'_>,
) {
    for m in &before.modules {
        let DyingModule::SlowDeath {
            behavior,
            flags,
            destruction_frame,
        } = *m
        else {
            continue;
        };
        if flags & SLOW_DEATH_ACTIVATED == 0 || frame < destruction_frame {
            continue;
        }
        if let Some(d) = behavior_data(object, ctx, behavior).and_then(slow_death) {
            sounds.slow_death_phase(d, SD_FINAL, object, player, ctx);
        }
    }
}
