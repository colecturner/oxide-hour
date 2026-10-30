// Based on EA's ActiveBody.cpp, ImmortalBody.cpp and InactiveBody.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Body modules' health: `ActiveBody` (with `StructureBody`,
//! `HighlanderBody`, `HiveStructureBody` and `UndeadBody`, which change
//! only how damage is taken), `ImmortalBody`, which never drops below one
//! hit point, and `InactiveBody`, which has none. Damage, healing,
//! subdual and the damage FX are not ported yet.
use crate::game_logic::is_kind_of;
use crate::module::{ModuleState, ObjectChanges};
use crate::object::Object;
use iron_dunes_data::global_data::GlobalData;
use iron_dunes_data::module::ActiveBodyModuleData;
use iron_dunes_data::thing::{GeometryInfo, ThingTemplate, GEOMETRY_NAMES};

/// `BodyDamageType`.
pub const BODY_PRISTINE: u8 = 0;
pub const BODY_DAMAGED: u8 = 1;
pub const BODY_REALLYDAMAGED: u8 = 2;
pub const BODY_RUBBLE: u8 = 3;

/// The body's damage state (`BODY_PRISTINE` without a body).
pub(crate) fn damage_state(list: &crate::object::ObjectList, object: usize) -> u8 {
    let o = &list.objects[object];
    o.body
        .and_then(|b| match &o.modules[b].state {
            ModuleState::ActiveBody(body) => Some(body.damage_state),
            _ => None,
        })
        .unwrap_or(BODY_PRISTINE)
}

/// `OBJECT_STATUS_NO_COLLISIONS`.
const OBJECT_STATUS_NO_COLLISIONS: u128 = 1 << 5;

/// `ArmorSetFlags` bits: `ARMORSET_VETERAN`, `ELITE` and `HERO`.
const ARMORSET_VETERANCY: [u32; 3] = [1 << 0, 1 << 1, 1 << 2];

/// The `GlobalData` values bodies read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyGlobals {
    pub unit_damaged_thresh: f32,
    pub unit_really_damaged_thresh: f32,
    pub default_structure_rubble_height: f32,
    /// Indexed by veterancy level.
    pub health_bonus: [f32; 4],
}

impl BodyGlobals {
    pub fn new(global: &GlobalData) -> Self {
        Self {
            unit_damaged_thresh: global.unit_damaged_thresh,
            unit_really_damaged_thresh: global.unit_really_damaged_thresh,
            default_structure_rubble_height: global.default_structure_rubble_height,
            health_bonus: global.health_bonus,
        }
    }
}

/// An `ActiveBody`'s health.
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveBody {
    pub current_health: f32,
    pub prev_health: f32,
    pub max_health: f32,
    pub initial_health: f32,
    /// A `BodyDamageType`.
    pub damage_state: u8,
    pub indestructible: bool,
    /// Bits indexed by `ARMOR_SET_NAMES`.
    pub armor_set_flags: u32,
    /// `ImmortalBody`.
    pub immortal: bool,
}

/// `MaxHealthChangeType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaxHealthChange {
    SameCurrentHealth,
    PreserveRatio,
    AddCurrentHealthToo,
    FullyHeal,
}

/// `calcDamageState`.
fn calc_damage_state(health: f32, max_health: f32, globals: &BodyGlobals) -> u8 {
    let ratio = health / max_health;
    if ratio > globals.unit_damaged_thresh {
        BODY_PRISTINE
    } else if ratio > globals.unit_really_damaged_thresh {
        BODY_DAMAGED
    } else if ratio > 0.0 {
        BODY_REALLYDAMAGED
    } else {
        BODY_RUBBLE
    }
}

/// `GeometryInfo::setMaxHeightAbovePosition`: a sphere's radius, or a
/// box's or cylinder's height.
pub(crate) fn set_max_height_above_position(geometry: &mut GeometryInfo, z: f32) {
    match GEOMETRY_NAMES[geometry.geometry_type] {
        "SPHERE" => geometry.major_radius = z,
        _ => geometry.height = z,
    }
}

/// The rubble a structure's body becomes: its geometry drops to the
/// rubble height (the template's, or the default when not positive) and
/// nothing collides with it. The pathfinder's update is not ported.
fn rubble_height(thing: &ThingTemplate, globals: &BodyGlobals) -> f32 {
    let height = f32::from(thing.structure_rubble_height);
    if height <= 0.0 {
        globals.default_structure_rubble_height
    } else {
        height
    }
}

impl ActiveBody {
    /// The constructor: the data's health, then `setCorrectDamageState`.
    /// The armor set is chosen when it is needed.
    pub(crate) fn new(
        data: &ActiveBodyModuleData,
        immortal: bool,
        thing: &ThingTemplate,
        globals: &BodyGlobals,
        changes: &mut ObjectChanges,
    ) -> Self {
        let body = Self {
            current_health: data.initial_health,
            prev_health: data.initial_health,
            max_health: data.max_health,
            initial_health: data.initial_health,
            damage_state: calc_damage_state(data.initial_health, data.max_health, globals),
            indestructible: false,
            armor_set_flags: 0,
            immortal,
        };
        if body.damage_state == BODY_RUBBLE && is_kind_of(thing, "STRUCTURE") {
            changes.max_height_above_position = Some(rubble_height(thing, globals));
            changes.status |= OBJECT_STATUS_NO_COLLISIONS;
        }
        body
    }
}

/// The object's body (the last body module made), if active.
fn active_body(object: &mut Object) -> Option<&mut ActiveBody> {
    let module = object.body?;
    match &mut object.modules[module].state {
        ModuleState::ActiveBody(body) => Some(body),
        _ => None,
    }
}

/// `getHealth`: an inactive body has none.
pub fn health(object: &Object) -> f32 {
    match object.body.map(|m| &object.modules[m].state) {
        Some(ModuleState::ActiveBody(body)) => body.current_health,
        _ => 0.0,
    }
}

/// `getMaxHealth`, 0 without an active body.
pub fn max_health(object: &Object) -> f32 {
    match object.body.map(|m| &object.modules[m].state) {
        Some(ModuleState::ActiveBody(body)) => body.max_health,
        _ => 0.0,
    }
}

/// `internalChangeHealth`: capped to the body's range (an immortal body
/// keeps one hit point), then `setCorrectDamageState` and the effectively
/// dead flag. The visual damage state and the radar are client and
/// unported effects.
pub(crate) fn internal_change_health(
    object: &mut Object,
    thing: &ThingTemplate,
    globals: &BodyGlobals,
    delta: f32,
) {
    let Some(body) = active_body(object) else {
        return;
    };
    let mut delta = delta;
    if body.immortal {
        delta = delta.max(-body.current_health + 1.0);
    }
    body.prev_health = body.current_health;
    body.current_health += delta;
    if body.current_health > body.max_health {
        body.current_health = body.max_health;
    }
    if body.current_health < 0.0 {
        body.current_health = 0.0;
    }
    body.damage_state = calc_damage_state(body.current_health, body.max_health, globals);
    let (rubble, dead) = (body.damage_state == BODY_RUBBLE, body.current_health <= 0.0);
    if rubble && is_kind_of(thing, "STRUCTURE") {
        set_max_height_above_position(&mut object.geometry, rubble_height(thing, globals));
        object.status |= OBJECT_STATUS_NO_COLLISIONS;
    }
    object.effectively_dead = dead;
}

/// `setMaxHealth`: the initial health follows the maximum, and the current
/// health changes as asked, then is clipped to the new maximum.
pub(crate) fn set_max_health(
    object: &mut Object,
    thing: &ThingTemplate,
    globals: &BodyGlobals,
    max_health: f32,
    change: MaxHealthChange,
) {
    let Some(body) = active_body(object) else {
        return;
    };
    let prev_max_health = body.max_health;
    body.max_health = max_health;
    body.initial_health = max_health;
    let current = body.current_health;
    let delta = match change {
        MaxHealthChange::PreserveRatio => Some(max_health * (current / prev_max_health) - current),
        MaxHealthChange::AddCurrentHealthToo => Some(max_health - prev_max_health),
        MaxHealthChange::SameCurrentHealth => None,
        MaxHealthChange::FullyHeal => Some(max_health - current),
    };
    if let Some(delta) = delta {
        internal_change_health(object, thing, globals, delta);
    }
    let Some(body) = active_body(object) else {
        return;
    };
    if body.current_health > max_health {
        let delta = max_health - body.current_health;
        internal_change_health(object, thing, globals, delta);
    }
}

/// `setInitialHealth`: a percentage of the initial health.
pub(crate) fn set_initial_health(
    object: &mut Object,
    thing: &ThingTemplate,
    globals: &BodyGlobals,
    percent: i32,
) {
    let Some(body) = active_body(object) else {
        return;
    };
    body.prev_health = body.current_health;
    let new_health = percent as f32 / 100.0 * body.initial_health;
    let delta = new_health - body.current_health;
    internal_change_health(object, thing, globals, delta);
}

/// `setIndestructible`. A bridge mirrors it on its towers, which are not
/// made yet.
pub(crate) fn set_indestructible(object: &mut Object, indestructible: bool) {
    if let Some(body) = active_body(object) {
        body.indestructible = indestructible;
    }
}

/// `ActiveBody::onVeterancyLevelChanged`: the maximum health scales by
/// the ratio of the levels' health bonuses, keeping the health ratio, and
/// the level's armor set flag replaces the others. The promotion sound
/// and the control bar are client effects.
pub(crate) fn on_veterancy_level_changed(
    object: &mut Object,
    thing: &ThingTemplate,
    globals: &BodyGlobals,
    old: usize,
    level: usize,
) {
    if old == level {
        return;
    }
    let Some(body) = active_body(object) else {
        return;
    };
    let mult = globals.health_bonus[level] / globals.health_bonus[old];
    let max_health = body.max_health * mult;
    set_max_health(
        object,
        thing,
        globals,
        max_health,
        MaxHealthChange::PreserveRatio,
    );
    let Some(body) = active_body(object) else {
        return;
    };
    body.armor_set_flags &= !ARMORSET_VETERANCY.iter().sum::<u32>();
    if level > 0 {
        body.armor_set_flags |= ARMORSET_VETERANCY[level - 1];
    }
}
