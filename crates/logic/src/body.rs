// Based on EA's ActiveBody.cpp, ImmortalBody.cpp and InactiveBody.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Body modules' health: `ActiveBody` (with `StructureBody`,
//! `HighlanderBody`, `HiveStructureBody` and `UndeadBody`, which change
//! only how damage is taken), `ImmortalBody`, which never drops below one
//! hit point, and `InactiveBody`, which has none. Damage, healing,
//! subdual and the damage modules' callbacks are ported; their client
//! effects and the damage FX are not modelled.
use crate::module::{ModuleState, ObjectChanges};
use crate::object::{NewObjectContext, Object, ObjectList};
use iron_dunes_data::armor::{ArmorStore, DAMAGE_TYPE_NAMES};
use iron_dunes_data::global_data::GlobalData;
use iron_dunes_data::module::{ActiveBodyModuleData, ModuleData, MODULEINTERFACE_DAMAGE};
use iron_dunes_data::thing::{ArmorTemplateSet, GeometryInfo, ThingTemplate, GEOMETRY_NAMES};
use std::io;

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

/// `ARMORSET_SECOND_LIFE`.
const ARMORSET_SECOND_LIFE: u32 = 1 << 5;

/// `ARMORSET_PLAYER_UPGRADE`.
pub(crate) const ARMORSET_PLAYER_UPGRADE: u32 = 1 << 3;

/// The `GlobalData` values bodies and their damage callbacks read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyGlobals {
    pub unit_damaged_thresh: f32,
    pub unit_really_damaged_thresh: f32,
    pub default_structure_rubble_height: f32,
    /// Indexed by veterancy level.
    pub health_bonus: [f32; 4],
    /// `GlobalData::m_baseRegenDelay`, which `BaseRegenerateUpdate`'s
    /// damage callback wakes after.
    pub base_regen_delay: u32,
    /// `GlobalData::m_soloPlayerHealthBonusForDifficulty`, by player type
    /// (human, computer) then difficulty.
    pub solo_player_health_bonus_for_difficulty: [[f32; 3]; 2],
}

impl BodyGlobals {
    pub fn new(global: &GlobalData) -> Self {
        Self {
            unit_damaged_thresh: global.unit_damaged_thresh,
            unit_really_damaged_thresh: global.unit_really_damaged_thresh,
            default_structure_rubble_height: global.default_structure_rubble_height,
            health_bonus: global.health_bonus,
            base_regen_delay: global.base_regen_delay,
            solo_player_health_bonus_for_difficulty: global.solo_player_health_bonus_for_difficulty,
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
    /// `UndeadBody`'s `m_isSecondLife`.
    pub is_second_life: bool,
    /// `BodyModule::m_damageScalar` (`reference/ea-BodyModule.h:280-305`):
    /// damage taken is multiplied by this after armor, except unresistable
    /// damage. A battle plan's armor bonus multiplies it.
    pub damage_scalar: f32,
    /// The frames it was last damaged and healed, `0xffffffff` before.
    pub last_damage_timestamp: u32,
    pub last_healing_timestamp: u32,
    /// The last damage's source and type.
    pub last_damage_source: crate::object::ObjectId,
    /// `m_lastDamageCleared`.
    pub last_damage_cleared: bool,
    /// `m_lastDamageInfo`'s `m_sourceTemplate`, kept for scripts after the
    /// attacker has gone.
    pub last_damage_source_template: Option<usize>,
    /// `m_lastDamageInfo`'s `m_sourcePlayerMask`, as a player.
    pub last_damage_source_player: Option<usize>,
    pub last_damage_type: usize,
    /// `m_frontCrushed` and `m_backCrushed`.
    pub front_crushed: bool,
    pub back_crushed: bool,
    /// `m_currentSubdualDamage`.
    pub current_subdual_damage: f32,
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
/// nothing collides with it; [`reclassify_rubble`] updates the pathfinder.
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
            is_second_life: false,
            damage_scalar: 1.0,
            last_damage_timestamp: 0xffff_ffff,
            last_healing_timestamp: 0xffff_ffff,
            last_damage_source: crate::object::INVALID_ID,
            last_damage_cleared: false,
            last_damage_source_template: None,
            last_damage_source_player: None,
            last_damage_type: 0,
            front_crushed: false,
            back_crushed: false,
            current_subdual_damage: 0.0,
        };
        if body.damage_state == BODY_RUBBLE && kind_of!(thing, "STRUCTURE") {
            changes.max_height_above_position = Some(rubble_height(thing, globals));
            changes.status |= OBJECT_STATUS_NO_COLLISIONS;
        }
        body
    }
}

/// The object's body (the last body module made), if active.
/// The active body, to read.
/// `getClearableLastAttacker`.
pub(crate) fn clearable_last_attacker(object: &Object) -> Option<crate::object::ObjectId> {
    let body = active_body_data(object)?;
    (!body.last_damage_cleared && body.last_damage_source != crate::object::INVALID_ID)
        .then_some(body.last_damage_source)
}

/// `clearLastAttacker`.
pub(crate) fn clear_last_attacker(object: &mut Object) {
    if let Some(body) = active_body(object) {
        body.last_damage_cleared = true;
    }
}

/// `getLastDamageInfo()->in.m_sourceID`.
pub(crate) fn last_damage_source(object: &Object) -> crate::object::ObjectId {
    active_body_data(object).map_or(crate::object::INVALID_ID, |body| body.last_damage_source)
}

/// The `ActiveBodyModuleData` of an `ActiveBody` or of a body built on it
/// (`HiveStructureBody`, `UndeadBody`), which parse the same fields, the
/// subdual cap and heal rate among them.
fn active_body_module_data(data: Option<&ModuleData>) -> Option<&ActiveBodyModuleData> {
    match data? {
        ModuleData::ActiveBody(d) => Some(d),
        ModuleData::HiveStructureBody(d) => Some(&d.body),
        ModuleData::UndeadBody(d) => Some(&d.body),
        _ => None,
    }
}

pub(crate) fn active_body_data(object: &Object) -> Option<&ActiveBody> {
    let module = object.body?;
    match &object.modules[module].state {
        ModuleState::ActiveBody(body) => Some(body),
        _ => None,
    }
}

fn active_body(object: &mut Object) -> Option<&mut ActiveBody> {
    let module = object.body?;
    match &mut object.modules[module].state {
        ModuleState::ActiveBody(body) => Some(body),
        _ => None,
    }
}

/// `BodyModuleInterface::setArmorSetFlag`: `ActiveBody` sets the bit in
/// `m_curArmorSetFlags` (`ea-ActiveBody.h:100`); the next damage picks
/// its armor set from them. Other bodies ignore it.
pub(crate) fn set_armor_set_flag(object: &mut Object, flag: u32) {
    if let Some(body) = active_body(object) {
        body.armor_set_flags |= flag;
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

/// `BodyModule::getDamageScalar`, 1 without an active body. It is part of
/// `Object::crc` (`reference/ea-Object.cpp:3904-4016`).
pub fn damage_scalar(object: &Object) -> f32 {
    match object.body.map(|m| &object.modules[m].state) {
        Some(ModuleState::ActiveBody(body)) => body.damage_scalar,
        _ => 1.0,
    }
}

/// `BodyModule::applyDamageScalar`: multiply the damage taken.
pub fn apply_damage_scalar(object: &mut Object, scalar: f32) {
    if let Some(ModuleState::ActiveBody(body)) = object.body.map(|m| &mut object.modules[m].state) {
        body.damage_scalar *= scalar;
    }
}

/// `internalChangeHealth`: capped to the body's range (an immortal body
/// keeps one hit point), then `setCorrectDamageState` and the effectively
/// dead flag. The visual damage state and the radar are client and
/// unported effects.
#[must_use = "a rubble structure is reclassified in the pathfinder"]
pub(crate) fn internal_change_health(
    object: &mut Object,
    thing: &ThingTemplate,
    globals: &BodyGlobals,
    delta: f32,
) -> bool {
    let Some(body) = active_body(object) else {
        return false;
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
    let rubble = rubble && kind_of!(thing, "STRUCTURE");
    if rubble {
        set_max_height_above_position(&mut object.geometry, rubble_height(thing, globals));
        object.status |= OBJECT_STATUS_NO_COLLISIONS;
    }
    object.effectively_dead = dead;
    rubble
}

/// The pathfinder half of `setCorrectDamageState`: a structure that is
/// rubble after a health change leaves the pathfind map and is added
/// again, as rubble pathfinds differently (`ActiveBody.cpp:222-224`).
/// `rubble` is what [`internal_change_health`] returned.
pub(crate) fn reclassify_rubble(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    rubble: bool,
) -> io::Result<()> {
    if rubble {
        crate::pathfind::remove_object_from_pathfind_map(list, ctx, object)?;
        crate::pathfind::add_object_to_pathfind_map(list, ctx, object);
    }
    Ok(())
}

/// `setMaxHealth`: the initial health follows the maximum, and the current
/// health changes as asked, then is clipped to the new maximum. Returns
/// [`internal_change_health`]'s rubble flag.
#[must_use = "a rubble structure is reclassified in the pathfinder"]
pub(crate) fn set_max_health(
    object: &mut Object,
    thing: &ThingTemplate,
    globals: &BodyGlobals,
    max_health: f32,
    change: MaxHealthChange,
) -> bool {
    let Some(body) = active_body(object) else {
        return false;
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
    let mut rubble = false;
    if let Some(delta) = delta {
        rubble = internal_change_health(object, thing, globals, delta);
    }
    let Some(body) = active_body(object) else {
        return rubble;
    };
    if body.current_health > max_health {
        let delta = max_health - body.current_health;
        rubble = internal_change_health(object, thing, globals, delta);
    }
    rubble
}

/// `setInitialHealth`'s `Real factor = initialPercent/100.0f`
/// (`reference/ea-ActiveBody.cpp:879-891`), which retail computes as a
/// multiply by the rounded reciprocal `0.01f`: a nexus at 98% of 99999 is
/// 0x47BF6782 in retail, not the quotient's 0x47BF6783.
fn initial_health_factor(percent: i32) -> f32 {
    percent as f32 * 0.01
}

/// `setInitialHealth`: a percentage of the initial health. Returns
/// [`internal_change_health`]'s rubble flag.
#[must_use = "a rubble structure is reclassified in the pathfinder"]
pub(crate) fn set_initial_health(
    object: &mut Object,
    thing: &ThingTemplate,
    globals: &BodyGlobals,
    percent: i32,
) -> bool {
    let Some(body) = active_body(object) else {
        return false;
    };
    body.prev_health = body.current_health;
    let new_health = initial_health_factor(percent) * body.initial_health;
    let delta = new_health - body.current_health;
    internal_change_health(object, thing, globals, delta)
}

/// `setIndestructible`. A bridge mirrors it on its towers.
pub(crate) fn set_indestructible(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    index: usize,
    indestructible: bool,
) {
    if let Some(body) = active_body(&mut list.objects[index]) {
        body.indestructible = indestructible;
    }
    let thing = &ctx.things.templates[list.objects[index].template];
    if !kind_of!(thing, "BRIDGE") {
        return;
    }
    let towers = list.objects[index]
        .modules
        .iter()
        .find_map(|m| match m.state {
            ModuleState::Bridge { towers, .. } => Some(towers),
            _ => None,
        });
    for tower in towers.into_iter().flatten() {
        if let Some(tower) = list.find(tower) {
            if let Some(body) = active_body(&mut list.objects[tower]) {
                body.indestructible = indestructible;
            }
        }
    }
}

/// `isIndestructible`: an inactive body always is.
pub(crate) fn is_indestructible(object: &Object) -> bool {
    match object.body.map(|m| &object.modules[m].state) {
        Some(ModuleState::ActiveBody(body)) => body.indestructible,
        _ => true,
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
    // The health ratio is kept, so a living object never turns to rubble.
    let _ = set_max_health(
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

/// `ThingTemplate::findArmorTemplateSet`, the sparse match finder's best
/// set for the flags: the most of their bits, then the fewest other bits
/// (the first of equals).
fn find_armor_template_set(thing: &ThingTemplate, flags: u32) -> Option<&ArmorTemplateSet> {
    let flags = u128::from(flags);
    let mut result = None;
    let (mut best_match, mut best_extraneous) = (0, 999);
    for set in &thing.armor_sets {
        let matched = (flags & set.conditions).count_ones();
        let extraneous = (!flags & set.conditions).count_ones();
        if matched > best_match || (matched >= best_match && extraneous < best_extraneous) {
            result = Some(set);
            best_match = matched;
            best_extraneous = extraneous;
        }
    }
    result
}

/// `ActiveBody::validateArmorAndDamageFX` then `Armor::adjustDamage`:
/// the armor of the set the body's flags pick scales the amount by the
/// damage type's coefficient (unresistable types are not scaled), at
/// least 0; no armor leaves it as is.
fn adjust_damage(
    thing: &ThingTemplate,
    armors: &ArmorStore,
    flags: u32,
    damage_type: usize,
    amount: f32,
) -> f32 {
    let armor = find_armor_template_set(thing, flags)
        .and_then(|set| set.armor)
        .and_then(|key| armors.templates.get(&key));
    let Some(armor) = armor else {
        return amount;
    };
    if matches!(
        DAMAGE_TYPE_NAMES[damage_type],
        "UNRESISTABLE" | "SUBDUAL_UNRESISTABLE"
    ) {
        return amount;
    }
    (amount * armor.damage_coefficient[damage_type]).max(0.0)
}

/// `ContainModuleInterface::isImmuneToClearBuildingAttacks`: only a
/// `GarrisonContain` can say no; `OpenContain`, and so an overlord and a
/// tunnel, is immune, as the original overrides it to be.
fn is_immune_to_clear_building_attacks(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> bool {
    match crate::contain::contain_module_data(list, ctx, object) {
        Some(ModuleData::GarrisonContain(d)) => d.immune_to_clear_building_attacks,
        _ => true,
    }
}

/// `Object::estimateDamage`: none without a body or, inactive, but for
/// unresistable damage. Subdual only for those it can subdue; clearing a
/// garrison's occupants is worth one only when it holds someone and is
/// garrisonable and not immune; a structure being built is no sniper's
/// target. Else what the armor leaves of it.
pub fn estimate_damage(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    damage_type: usize,
    amount: f32,
) -> io::Result<f32> {
    let o = &list.objects[object];
    let Some(module) = o.body else {
        return Ok(0.0);
    };
    let name = DAMAGE_TYPE_NAMES[damage_type];
    let ModuleState::ActiveBody(state) = &o.modules[module].state else {
        return Ok(if name == "UNRESISTABLE" { amount } else { 0.0 });
    };
    let thing = &ctx.things.templates[o.template];
    if name.starts_with("SUBDUAL_") {
        let cap = active_body_module_data(crate::upgrade::module_data(list, ctx, object, module))
            .map_or(0.0, |d| d.subdual_damage_cap);
        if cap <= 0.0 {
            return Ok(0.0);
        }
    }
    if name == "KILL_GARRISONED" {
        let occupied = crate::contain::contain_count(list, ctx, object) > 0;
        let garrisonable = crate::partition::is_garrisonable(list, ctx, object);
        let immune = is_immune_to_clear_building_attacks(list, ctx, object);
        return Ok(if occupied && garrisonable && !immune {
            1.0
        } else {
            0.0
        });
    }
    if name == "SNIPER"
        && kind_of!(thing, "STRUCTURE")
        && o.status & crate::object::OBJECT_STATUS_UNDER_CONSTRUCTION != 0
    {
        return Ok(0.0);
    }
    Ok(adjust_damage(
        thing,
        ctx.armors,
        state.armor_set_flags,
        damage_type,
        amount,
    ))
}

/// What `attemptDamage` reads of a `DamageInfo`.
pub struct DamageInfo {
    /// An index into [`DAMAGE_TYPE_NAMES`].
    pub damage_type: usize,
    /// An index into [`DEATH_NAMES`](iron_dunes_data::armor::DEATH_NAMES).
    pub death_type: usize,
    /// The damage's source.
    pub source: Option<usize>,
    pub amount: f32,
    /// `m_kill`: it dies no matter what.
    pub kill: bool,
    /// `m_damageStatusType`: the status a `STATUS` hit sets, an index into
    /// [`OBJECT_STATUS_NAMES`](iron_dunes_data::weapon::OBJECT_STATUS_NAMES)
    /// (`OBJECT_STATUS_NONE`, 0, otherwise).
    pub status_type: usize,
}

/// Damage modules whose `onDamage` is empty in the original. The containers
/// inherit `OpenContain`'s empty callback; `GarrisonContain` and
/// `OverchargeBehavior` override it with an empty body; `BoneFXDamage` and
/// `TransitionDamageFX` leave the damage callback to their state one.
const EMPTY_ON_DAMAGE_MODULES: [&[u8]; 16] = [
    b"BoneFXDamage",
    b"CaveContain",
    b"GarrisonContain",
    b"HealContain",
    b"HelixContain",
    b"InternetHackContain",
    b"MobNexusContain",
    b"OpenContain",
    b"OverchargeBehavior",
    b"OverlordContain",
    b"ParachuteContain",
    b"RailedTransportContain",
    b"RiderChangeContain",
    b"TransitionDamageFX",
    b"TransportContain",
    b"TunnelContain",
];

/// `Object::setStatus` of `OBJECT_STATUS_REPULSOR`: setting it where it was
/// clear has the object's `ObjectRepulsorHelper` sleep until two seconds
/// from now, when it clears the status again
/// (`reference/ea-Object.cpp:978-994`, `ObjectHelper::sleepUntil`, which
/// does nothing for a destroyed object).
pub(crate) fn set_repulsor_status(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    set: bool,
) {
    let old = list.objects[object].status;
    let repulsor = crate::physics::OBJECT_STATUS_REPULSOR;
    if !set {
        list.objects[object].status &= !repulsor;
        return;
    }
    list.objects[object].status |= repulsor;
    if old & repulsor != 0 || old & crate::object::OBJECT_STATUS_DESTROYED != 0 {
        return;
    }
    let helper = list.objects[object]
        .modules
        .iter()
        .position(|m| m.kind == crate::module::ModuleKind::Helper(crate::module::Helper::Repulsor));
    if let Some(helper) = helper {
        // `2*LOGICFRAMES_PER_SECOND`.
        wake_module(list, ctx, object, helper, 2 * 30);
    }
}

/// `ObjectRepulsorHelper::update`: woken, it clears the object's
/// `OBJECT_STATUS_REPULSOR` and sleeps until it is woken again.
pub(crate) fn update_repulsor_helper(list: &mut ObjectList, object: usize) -> u32 {
    list.objects[object].status &= !crate::physics::OBJECT_STATUS_REPULSOR;
    crate::update::UPDATE_SLEEP_FOREVER
}

/// `setWakeFrame`, with the module's own phase.
pub(crate) fn wake_module(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    delay: u32,
) {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let phase = o.modules[module].update_phase(&thing.behavior_modules);
    list.sleepy_updates.set_wake_frame(
        &mut list.objects,
        crate::update::UpdateRef { object, module },
        ctx.frame,
        delay,
        phase,
    );
}

/// The object's damage modules, by index: every behavior module with
/// `DamageModuleInterface`, as `Object::attemptDamage` and
/// `attemptHealing` walk them.
fn damage_modules(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Vec<(usize, Vec<u8>)> {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    (0..o.modules.len())
        .filter_map(|module| match o.modules[module].kind {
            crate::module::ModuleKind::Behavior(i) => {
                let nugget = &thing.behavior_modules[i];
                (nugget.interfaces & MODULEINTERFACE_DAMAGE != 0)
                    .then(|| (module, nugget.name.clone()))
            }
            crate::module::ModuleKind::Helper(_) => None,
        })
        .collect()
}

/// The damage modules' `onDamage`: `AutoHealBehavior` healing itself,
/// active and with a start delay, restarts it, and without one wakes
/// if ready to heal; `PoisonedBehavior` takes poison; a mine follows its
/// health; `FireWeaponWhenDamagedBehavior` reacts; a warehouse suppresses
/// its self-heal for `SelfHealSupression` frames; a base regenerator wakes
/// after `BaseRegenDelay` for non-healing damage and sleeps forever for
/// healing damage. The other stock damage modules' callbacks are empty
/// ([`EMPTY_ON_DAMAGE_MODULES`]). A healing hit normally takes
/// the body's `onHealing` path instead, so only a module's own defensive
/// case reaches this with `DAMAGE_HEALING` (the regression test feeds it
/// directly).
pub fn on_damage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    info: &DamageInfo,
    dealt: f32,
) -> io::Result<()> {
    for (module, name) in damage_modules(list, ctx, object) {
        if EMPTY_ON_DAMAGE_MODULES.contains(&name.as_slice()) {
            continue;
        }
        match crate::upgrade::module_data(list, ctx, object, module) {
            Some(ModuleData::AutoHealBehavior(d)) => {
                let m = &list.objects[object].modules[module];
                let ModuleState::AutoHeal {
                    stopped,
                    soonest_heal_frame,
                } = m.state
                else {
                    unreachable!("an AutoHealBehavior");
                };
                if stopped || !m.upgrade.as_ref().is_some_and(|u| u.executed) || d.radius != 0.0 {
                    continue;
                }
                if d.start_healing_delay > 0 {
                    wake_module(list, ctx, object, module, d.start_healing_delay);
                } else if ctx.frame > soonest_heal_frame {
                    wake_module(list, ctx, object, module, crate::update::UPDATE_SLEEP_NONE);
                }
            }
            Some(ModuleData::PoisonedBehavior(d)) => {
                crate::poison::on_damage(list, ctx, object, module, d, info, dealt);
            }
            Some(ModuleData::SpawnBehavior(_)) => {
                crate::spawn::on_damage(list, ctx, object, module, dealt);
            }
            Some(ModuleData::FlammableUpdate(d)) => {
                crate::flammable::on_damage(list, ctx, object, module, d, info.damage_type, dealt);
            }
            Some(ModuleData::FireWeaponWhenDamagedBehavior(d)) => {
                crate::weapon::on_damage_fire_when_damaged(
                    list,
                    ctx,
                    object,
                    module,
                    d,
                    info.damage_type,
                    dealt,
                )?;
            }
            Some(ModuleData::MinefieldBehavior(d)) => {
                crate::minefield::on_damage(
                    list,
                    ctx,
                    object,
                    module,
                    d,
                    info.damage_type,
                    info.source,
                )?;
            }
            Some(ModuleData::BridgeBehavior(_)) => {
                crate::bridge::on_damage(list, ctx, object, info)?;
            }
            Some(ModuleData::SupplyWarehouseCripplingBehavior(d)) => {
                // `resetSelfHealSupression` then `setWakeFrame` for the
                // suppressed interval.
                wake_module(list, ctx, object, module, d.self_heal_supression);
            }
            _ if name == b"BaseRegenerateUpdate" => {
                let delay = if ctx.base_regen_health_percent_per_second > 0.0
                    && DAMAGE_TYPE_NAMES[info.damage_type] != "HEALING"
                {
                    ctx.body.base_regen_delay
                } else {
                    crate::update::UPDATE_SLEEP_FOREVER
                };
                wake_module(list, ctx, object, module, delay);
            }
            _ if name == b"BridgeTowerBehavior" => {
                crate::bridge::tower_on_damage(list, ctx, object, info)?;
            }
            // Every stock damage module is handled above or listed as
            // empty; this catches a module outside the registry.
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!(
                        "{}'s onDamage is not ported",
                        String::from_utf8_lossy(&name)
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// `YELLOW_DAMAGE_PERCENT`.
const YELLOW_DAMAGE_PERCENT: f32 = 0.25;

/// `isFactionStructure`: any of the `KINDOFMASK_FS` kinds.
pub(crate) fn is_faction_structure(thing: &ThingTemplate) -> bool {
    use iron_dunes_data::thing::KIND_OF_NAMES;
    KIND_OF_NAMES
        .iter()
        .enumerate()
        .any(|(bit, name)| name.starts_with("FS_") && thing.kind_of & (1 << bit) != 0)
}

/// `HiveStructureBody::attemptDamage`'s choice: with a known shooter,
/// `Some` of the slave (of its spawner) or else the rider (of its
/// container) closest to the shooter, in two dimensions, the first of
/// equals; `None` with neither or no shooter.
fn hive_taker(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    hive: usize,
    info: &DamageInfo,
) -> io::Result<Option<Option<usize>>> {
    let o = &list.objects[hive];
    let candidates: Vec<usize> = if let Some(spawn) =
        o.modules.iter().find_map(|m| match &m.state {
            ModuleState::Spawn(spawn) => Some(spawn),
            _ => None,
        }) {
        spawn
            .spawn_ids
            .iter()
            .filter_map(|&id| list.find(id))
            .collect()
    } else if let Some(data) = crate::contain::contain_module_data(list, ctx, hive) {
        let riders = o.modules.iter().find_map(|m| match &m.state {
            ModuleState::Transport(c) | ModuleState::Overlord(c) => Some(c.contained.clone()),
            ModuleState::Garrison(g) => Some(g.contain.contained.clone()),
            _ => None,
        });
        match riders {
            Some(riders) => riders,
            // `OpenContain::getClosestRider` walks the module's own list.
            // A tunnel's or cave's is kept on its shared tracker instead,
            // so this list stays empty even when the system holds riders.
            None if matches!(
                data,
                ModuleData::TunnelContain(_) | ModuleData::CaveContain(_)
            ) =>
            {
                Vec::new()
            }
            // The remaining non-transport containers keep their riders only
            // as `contained_by` in this port. Retail's list is in entry
            // order, which the entering frame stands in for, ties in object
            // order.
            None => {
                let mut riders: Vec<usize> = list.riders_of(hive);
                riders.sort_by_key(|&rider| (list.objects[rider].contained_by_frame, rider));
                riders
            }
        }
    } else {
        return Ok(None);
    };
    let Some(shooter) = info.source.filter(|&s| list.is_live(s)) else {
        return Ok(None);
    };
    let [x, y, _] = list.objects[shooter].position;
    let mut closest: Option<(usize, f32)> = None;
    for c in candidates {
        let [cx, cy, _] = list.objects[c].position;
        let distance = (cx - x) * (cx - x) + (cy - y) * (cy - y);
        if closest.is_none_or(|(_, d)| d > distance) {
            closest = Some((c, distance));
        }
    }
    Ok(Some(closest.map(|c| c.0)))
}

/// `Object::attemptDamage` with `ActiveBody::attemptDamage`: an inactive
/// body has no health, and an indestructible or dead one takes none. The
/// armor scales the amount; healing is passed on, and an inactive body
/// swallows it without a health change or a module callback; subdual
/// damage on a body that cannot be subdued does nothing. A positive amount
/// lowers the health and is remembered as the last damage (within a frame
/// of the last, only one from a known attacker that is a unit or faction
/// structure replaces another's), its attacker's player attacks the
/// object's. Damage modules hear of it. A quarter-health drop draws for the
/// fear sound. Any damage at all scares a repulsable object. A human
/// player with retaliation mode on then has every idle friend near the
/// object (itself included) order a guard-retaliate on the attacker
/// ([`retaliate_against_aggressor`]). The damage effects and sounds are the
/// client's. If it dies, its killer scores it and its die
/// modules run; a body that has none takes unresistable damage as that. A hive's and an undead
/// body's own handling is ported (below); status damage and damage
/// modifiers from battle plans are not ported. A clear-building weapon kills
/// the garrisoned riders it can and leaves the building's own health alone.
/// A hit that leaves a pilot dead kills the rider of a bike or disables
/// another vehicle without hurting it.
/// Subdual damage, for a body
/// with a cap, adds to its subdual damage instead of taking health (the
/// rest goes on as for damage), and subdues it once that reaches its
/// greatest health.
pub fn attempt_damage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    info: &DamageInfo,
) -> io::Result<()> {
    attempt_damage_reporting(list, ctx, object, info).map(drop)
}

/// [`attempt_damage`] through a `DamageInfo` the caller goes on using for
/// further victims. `HighlanderBody::attemptDamage` and
/// `UndeadBody::attemptDamage` bind the damage by writing it into the
/// caller's `damageInfo->in.m_amount` before `ActiveBody::attemptDamage`
/// runs, so a loop that hands one damage info to every object in range
/// passes the bound amount on to the victims after it
/// (`HighlanderBody.cpp` attemptDamage; retail 0x6ce5f0 stores it at
/// `[damageInfo+0x24]`; `reference/checkouts/ea/GeneralsMD/.../Body/
/// UndeadBody.cpp:78-91`). A hive's slaves are not followed here.
pub fn attempt_damage_shared(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    info: &mut DamageInfo,
) -> io::Result<()> {
    let bound = bound_damage_amount(list, ctx, object, info);
    attempt_damage(list, ctx, object, info)?;
    info.amount = bound;
    Ok(())
}

/// The `in.m_amount` a body's own `attemptDamage` leaves in the damage info
/// it was given, from its health before the damage.
fn bound_damage_amount(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    info: &DamageInfo,
) -> f32 {
    let o = &list.objects[object];
    let Some(module) = o.body else {
        return info.amount;
    };
    let crate::module::ModuleKind::Behavior(i) = o.modules[module].kind else {
        return info.amount;
    };
    let ModuleState::ActiveBody(state) = &o.modules[module].state else {
        return info.amount;
    };
    let name = ctx.things.templates[o.template].behavior_modules[i]
        .name
        .as_slice();
    let type_name = DAMAGE_TYPE_NAMES[info.damage_type];
    if type_name == "UNRESISTABLE" {
        return info.amount;
    }
    match name {
        b"HighlanderBody" => info.amount.min(state.current_health - 1.0),
        b"UndeadBody" => {
            let health_damaging = !matches!(
                type_name,
                "STATUS"
                    | "SUBDUAL_MISSILE"
                    | "SUBDUAL_VEHICLE"
                    | "SUBDUAL_BUILDING"
                    | "SUBDUAL_UNRESISTABLE"
                    | "KILL_PILOT"
                    | "KILL_GARRISONED"
            );
            if !state.is_second_life && info.amount >= state.current_health && health_damaging {
                info.amount.min(state.current_health - 1.0)
            } else {
                info.amount
            }
        }
        _ => info.amount,
    }
}

/// [`attempt_damage`], with what it dealt. `UndeadBody::attemptDamage`:
/// on its first life, health-damaging damage (healing counts) other than
/// unresistable that would kill it leaves it a hit point, and once taken
/// its second life starts.
pub(crate) fn attempt_damage_reporting(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    info: &DamageInfo,
) -> io::Result<crate::slow_death::DamageOut> {
    let o = &list.objects[object];
    let undead = o.body.and_then(|module| {
        let thing = &ctx.things.templates[o.template];
        let crate::module::ModuleKind::Behavior(i) = o.modules[module].kind else {
            return None;
        };
        if thing.behavior_modules[i].name != b"UndeadBody" {
            return None;
        }
        let ModuleState::ActiveBody(state) = &o.modules[module].state else {
            return None;
        };
        let type_name = DAMAGE_TYPE_NAMES[info.damage_type];
        let health_damaging = !matches!(
            type_name,
            "STATUS"
                | "SUBDUAL_MISSILE"
                | "SUBDUAL_VEHICLE"
                | "SUBDUAL_BUILDING"
                | "SUBDUAL_UNRESISTABLE"
                | "KILL_PILOT"
                | "KILL_GARRISONED"
        );
        (type_name != "UNRESISTABLE"
            && !state.is_second_life
            && info.amount >= state.current_health
            && health_damaging)
            .then_some((module, state.current_health))
    });
    let Some((module, health)) = undead else {
        let out = attempt_damage_out(list, ctx, object, info)?;
        note_under_attack(list, ctx, object, info, out);
        return Ok(out);
    };
    let clamped = DamageInfo {
        damage_type: info.damage_type,
        death_type: info.death_type,
        source: info.source,
        amount: info.amount.min(health - 1.0),
        kill: info.kill,
        status_type: info.status_type,
    };
    let out = attempt_damage_out(list, ctx, object, &clamped)?;
    start_second_life(list, ctx, object, module, &clamped, out)?;
    note_under_attack(list, ctx, object, &clamped, out);
    Ok(out)
}

/// The end of `Object::attemptDamage`: actual damage other than penalty or
/// healing, from a source not of the object's controlling player
/// (`m_sourcePlayerMask`), goes to `Radar::tryUnderAttackEvent` when the
/// object is the local player's and on the radar. Those two tests are the
/// client's; the event keeps the order the damage was dealt in, which
/// decides which of a frame's hits the radar's suppression lets through.
fn note_under_attack(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    info: &DamageInfo,
    out: crate::slow_death::DamageOut,
) {
    let type_name = DAMAGE_TYPE_NAMES[info.damage_type];
    let attacked = out.dealt > 0.0 && type_name != "PENALTY" && type_name != "HEALING";
    if !attacked {
        return;
    }
    let player = crate::upgrade::controlling_player(list, ctx, object);
    if info
        .source
        .is_some_and(|s| crate::upgrade::controlling_player(list, ctx, s) == player)
    {
        return;
    }
    let o = &list.objects[object];
    let event = crate::fx_events::FxEvent::UnderAttack {
        object: o.id,
        template: o.template,
        team: o.team,
        player,
        position: o.position,
    };
    list.fx_events.push(event);
}

/// `UndeadBody::startSecondLife`: fully healed to its second life's
/// greatest health, in its second life's armor, it begins one of its
/// applicable slow deaths, rolled by their probabilities.
fn start_second_life(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    info: &DamageInfo,
    out: crate::slow_death::DamageOut,
) -> io::Result<()> {
    let Some(ModuleData::UndeadBody(d)) = crate::upgrade::module_data(list, ctx, object, module)
    else {
        unreachable!("an undead body");
    };
    let thing = &ctx.things.templates[list.objects[object].template];
    let o = &mut list.objects[object];
    if let Some(body) = active_body(o) {
        body.is_second_life = true;
    }
    // Fully healed to a positive maximum, it is never rubble.
    let _ = set_max_health(
        o,
        thing,
        &ctx.body,
        d.second_life_max_health,
        MaxHealthChange::FullyHeal,
    );
    if let Some(body) = active_body(o) {
        body.armor_set_flags |= ARMORSET_SECOND_LIFE;
    }
    crate::slow_death::begin_by_roll(list, ctx, object, info, out)
}

/// `ActiveBody::attemptDamage`'s `DAMAGE_KILL_GARRISONED`: kill up to
/// `floor(amount)` living riders in contained-list order, the damager
/// scoring each before it dies. Only an occupied, garrisonable and
/// non-immune container loses anyone.
fn kill_garrisoned(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    info: &DamageInfo,
) -> io::Result<()> {
    let kills_to_make = crate::partition::real_to_int_floor(info.amount);
    if kills_to_make <= 0
        || crate::contain::contain_count(list, ctx, object) == 0
        || !crate::partition::is_garrisonable(list, ctx, object)
        || is_immune_to_clear_building_attacks(list, ctx, object)
    {
        return Ok(());
    }
    let riders: Vec<usize> = list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
                Some(contain.contained.clone())
            }
            ModuleState::Garrison(state) => Some(state.contain.contained.clone()),
            _ => None,
        })
        .unwrap_or_default();
    let mut num_killed = 0;
    for rider in riders {
        if num_killed >= kills_to_make {
            break;
        }
        // `Object::isEffectivelyDead`.
        if list.objects[rider].effectively_dead {
            continue;
        }
        if let Some(damager) = info.source {
            crate::death::score_the_kill(list, ctx, damager, rider)?;
        }
        crate::death::kill(list, ctx, rider)?;
        num_killed += 1;
        // `recordClearedGarrisonedBuilding()`, for the killed rider's
        // player, as the original has it.
        let player = crate::upgrade::controlling_player(list, ctx, rider);
        if let Some(stats) = crate::academy::stats(ctx, player) {
            stats.cleared_garrisoned_buildings += 1;
        }
    }
    Ok(())
}

/// `ActiveBody::attemptDamage`'s `DAMAGE_KILLPILOT`: a vehicle's pilot dies,
/// not the vehicle. A combat bike (`RiderChangeContain`) is scuttled by
/// sending its rider out at once, or destroyed with its rider if it was
/// moving. Any other vehicle is left unmanned: disabled, deselected, idle,
/// on the neutral player's team and without veterancy; a carbomb blows itself
/// up instead. The client's sounds are not ported.
fn kill_pilot(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    info: &DamageInfo,
) -> io::Result<()> {
    let thing = &ctx.things.templates[list.objects[object].template];
    if !kind_of!(thing, "VEHICLE") {
        return Ok(());
    }
    // `ThePlayerList->getNeutralPlayer()->getAcademyStats()->
    // recordVehicleSniped()`, which the original makes after either branch;
    // no logic reads it, so it is made first here.
    if let Some(stats) = crate::academy::stats(ctx, 0) {
        stats.vehicles_sniped += 1;
    }
    let bike = (0..list.objects[object].modules.len()).any(|module| {
        matches!(
            crate::upgrade::module_data(list, ctx, object, module),
            Some(ModuleData::RiderChangeContain(_))
        )
    });
    if bike {
        let riders: Vec<usize> = list.objects[object]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Transport(contain) => Some(contain.contained.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let Some(&rider) = riders.first() else {
            return Ok(());
        };
        let moving = crate::pathfind::ai_module(list, object).is_some_and(|module| {
            matches!(
                &list.objects[object].modules[module].state,
                ModuleState::Ai(ai) if ai.is_moving()
            )
        });
        if moving {
            // The bike blows up with its rider still on it.
            if let Some(damager) = info.source {
                crate::death::score_the_kill(list, ctx, damager, object)?;
            }
            crate::death::kill(list, ctx, object)?;
        } else {
            // `AIUpdateInterface::aiEvacuateInstantly(TRUE, CMD_FROM_AI)`:
            // subdued objects stay shut, and stealth riders are exposed.
            if list.objects[object].disabled_mask & (1 << DISABLED_SUBDUED) == 0 {
                let stealth: Vec<usize> = riders
                    .iter()
                    .copied()
                    .filter(|&rider| {
                        kind_of!(
                            &ctx.things.templates[list.objects[rider].template],
                            "STEALTH_GARRISON"
                        )
                    })
                    .collect();
                for rider in stealth {
                    crate::stealth::mark_as_detected_by_ability(list, ctx, rider)?;
                }
                crate::contain::order_all_passengers_to_exit(list, ctx, object, true)?;
            }
            if let Some(damager) = info.source {
                crate::death::score_the_kill(list, ctx, damager, rider)?;
            }
            crate::death::kill(list, ctx, rider)?;
        }
        return Ok(());
    }
    let disabled = crate::physics::DISABLED_UNMANNED.trailing_zeros() as usize;
    crate::properties::set_disabled_result(list, object, disabled, ctx)?;
    // `ActiveBody::attemptDamage` deselects the unmanned vehicle for every
    // player before idling it and making it neutral
    // (`reference/ea-ActiveBody.cpp:427`).
    crate::dispatch::selection::deselect_object_from_all_players(list, ctx, object);
    if crate::pathfind::ai_module(list, object).is_some() {
        crate::ai_player::ai_idle(list, ctx, object)?;
    }
    if let Some(team) = ctx.players.players[0].default_team {
        crate::capture::set_team(list, ctx, object, team)?;
    }
    Ok(())
}

fn attempt_damage_out(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    info: &DamageInfo,
) -> io::Result<crate::slow_death::DamageOut> {
    // The shock wave belongs to this damage info only; damage this body
    // goes on to cause carries its own.
    let shockwave = list.pending_shockwave.take();
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let Some(module) = o.body else {
        return Ok(Default::default());
    };
    let name = match o.modules[module].kind {
        crate::module::ModuleKind::Behavior(i) => thing.behavior_modules[i].name.as_slice(),
        crate::module::ModuleKind::Helper(_) => b"",
    };
    if name == b"HiveStructureBody" {
        if let Some(ModuleData::HiveStructureBody(d)) =
            crate::upgrade::module_data(list, ctx, object, module)
        {
            let bit = 1u64 << info.damage_type;
            if d.damage_types_to_propagate_to_slaves & bit != 0 {
                match hive_taker(list, ctx, object, info)? {
                    // `slave->attemptDamage(damageInfo)` is the slave's
                    // `Object::attemptDamage`: its body, then the damage
                    // info's shock wave on the slave.
                    Some(Some(taker)) => {
                        list.pending_shockwave = shockwave;
                        let out = attempt_damage_reporting(list, ctx, taker, info);
                        list.pending_shockwave = None;
                        let out = out?;
                        crate::physics::apply_shockwave(list, ctx, shockwave, taker);
                        return Ok(out);
                    }
                    // Nothing to pass it to: swallowed, or taken as a
                    // structure's.
                    Some(None) if d.damage_types_to_swallow & bit != 0 => {
                        return Ok(Default::default())
                    }
                    _ => {}
                }
            }
        }
    }
    let type_name = DAMAGE_TYPE_NAMES[info.damage_type];
    let ModuleState::ActiveBody(state) = &o.modules[module].state else {
        if type_name == "HEALING" {
            // `InactiveBody::attemptDamage` hands healing to its
            // `attemptHealing`, which has no health to raise: the healing
            // is swallowed and no damage or healing modules hear of it.
            return attempt_healing(list, ctx, object, info.amount, info.source)
                .map(|()| Default::default());
        }
        // InactiveBody: no health, but unresistable damage runs the die
        // modules, once.
        if type_name == "UNRESISTABLE" {
            let ModuleState::InactiveBody { die_called } =
                &mut list.objects[object].modules[module].state
            else {
                return Ok(Default::default());
            };
            if !*die_called {
                *die_called = true;
                crate::death::on_die(list, ctx, object, info, Default::default())?;
            }
        }
        return Ok(Default::default());
    };
    if state.indestructible || o.effectively_dead {
        return Ok(Default::default());
    }
    let mut amount = info.amount;
    if name == b"HighlanderBody" && type_name != "UNRESISTABLE" {
        amount = amount.min(state.current_health - 1.0);
    }
    let mut amount = adjust_damage(
        thing,
        ctx.armors,
        state.armor_set_flags,
        info.damage_type,
        amount,
    );
    // `validateArmorAndDamageFX`'s `m_curDamageFX`.
    let damage_fx = find_armor_template_set(thing, state.armor_set_flags).and_then(|s| s.damage_fx);
    let mut already_handled = false;
    match type_name {
        "HEALING" => {
            attempt_healing(list, ctx, object, info.amount, info.source)?;
            return Ok(Default::default());
        }
        "KILL_GARRISONED" => {
            kill_garrisoned(list, ctx, object, info)?;
            already_handled = true;
        }
        "KILL_PILOT" => {
            kill_pilot(list, ctx, object, info)?;
            already_handled = true;
        }
        "STATUS" => {
            // The weapon's `m_damageStatusType`, for the damage amount's
            // msecs as whole frames (reference/ea-ActiveBody.cpp:484-491).
            do_status_damage(
                list,
                ctx,
                object,
                info.status_type,
                crate::status_damage::status_duration_from_msecs(amount),
            )?;
            already_handled = true;
        }
        _ => {}
    }
    if type_name.starts_with("SUBDUAL_") {
        let Some(data) =
            active_body_module_data(crate::upgrade::module_data(list, ctx, object, module))
        else {
            return Ok(Default::default());
        };
        let cap = data.subdual_damage_cap;
        if cap <= 0.0 {
            return Ok(Default::default());
        }
        // internalAddSubdualDamage, which only caps it.
        let body = active_body(&mut list.objects[object]).expect("an active body");
        let was = body.max_health <= body.current_subdual_damage;
        body.current_subdual_damage = (body.current_subdual_damage + amount).min(cap);
        let now = body.max_health <= body.current_subdual_damage;
        already_handled = true;
        if was != now {
            on_subdual_change(list, ctx, object, now)?;
        }
        notify_subdual_damage(list, ctx, object, data.subdual_damage_heal_rate, amount);
    }
    let o = &list.objects[object];
    let ModuleState::ActiveBody(state) = &o.modules[module].state else {
        unreachable!("an active body");
    };
    // `ActiveBody::attemptDamage`'s `allowModifier`: damage that no special
    // case or subdual consumed is scaled by the body's damage scalar (the
    // strategy center's defensive plan), except `DAMAGE_UNRESISTABLE`
    // (`reference/ea-ActiveBody.cpp:374-520`).
    if !already_handled && type_name != "UNRESISTABLE" {
        amount *= state.damage_scalar;
    }
    let mut out = crate::slow_death::DamageOut::default();
    if amount > 0.0 || info.kill {
        let amount = if info.kill {
            state.current_health
        } else {
            amount
        };
        let old_state = state.damage_state;
        let source_id = info
            .source
            .map_or(crate::object::INVALID_ID, |s| list.objects[s].id);
        let frame = ctx.frame;
        let replaces = {
            let (stamp, last) = (state.last_damage_timestamp, state.last_damage_source);
            if stamp != frame && stamp != frame.wrapping_sub(1) {
                true
            } else {
                match info.source {
                    None => false,
                    Some(source) => {
                        list.find(last).is_none() || {
                            let t = &ctx.things.templates[list.objects[source].template];
                            kind_of!(t, "VEHICLE")
                                || kind_of!(t, "INFANTRY")
                                || is_faction_structure(t)
                        }
                    }
                }
            }
        };
        // attemptDamage notes the damager's template, and the weapon the
        // player it fires for.
        let source_template = info.source.map(|s| list.objects[s].template);
        let source_player = info
            .source
            .map(|s| crate::upgrade::controlling_player(list, ctx, s));
        let o = &mut list.objects[object];
        let mut rubble = false;
        if !already_handled {
            rubble = internal_change_health(o, thing, &ctx.body, -amount);
        }
        let body = active_body(o).expect("an active body");
        if replaces {
            body.last_damage_source = source_id;
            body.last_damage_source_template = source_template;
            body.last_damage_source_player = source_player;
            body.last_damage_type = info.damage_type;
            body.last_damage_timestamp = frame;
            body.last_damage_cleared = false;
        }
        let (prev, cur, max) = (body.prev_health, body.current_health, body.max_health);
        out = crate::slow_death::DamageOut {
            dealt: amount,
            clipped: prev - cur,
        };
        let new_state = body.damage_state;
        let last_source = body.last_damage_source;
        reclassify_rubble(list, ctx, object, rubble)?;
        // Notify the player that they have been attacked by this player.
        if let Some(attacker) = list.find(last_source) {
            let attacker = crate::upgrade::controlling_player(list, ctx, attacker);
            let player = crate::upgrade::controlling_player(list, ctx, object);
            let player = &mut ctx.players.players[player];
            player.attacked_by.insert(attacker);
            player.attacked_frame = frame;
        }
        if cur < prev {
            on_damage(list, ctx, object, info, amount)?;
        }
        // Retail reads `m_curDamageState`, `m_prevHealth` and
        // `m_currentHealth` again after the damage modules
        // (`ea-ActiveBody.cpp:610-673`): a regenerating mine's `onDamage`
        // raises its health to `MIN_HEALTH` through `internalChangeHealth`,
        // so it neither dies nor draws the fear sound.
        let (new_state, prev, cur, max) = match active_body(&mut list.objects[object]) {
            Some(body) => (
                body.damage_state,
                body.prev_health,
                body.current_health,
                body.max_health,
            ),
            None => (new_state, prev, cur, max),
        };
        if new_state != old_state {
            on_body_damage_state_change(list, ctx, object, old_state, new_state, info.source)?;
            // `SoundOnDamaged` / `SoundOnReallyDamaged`, after the damage
            // modules (`ea-ActiveBody.cpp:633-645`).
            let field = match new_state {
                BODY_DAMAGED => Some("SoundOnDamaged"),
                BODY_REALLYDAMAGED => Some("SoundOnReallyDamaged"),
                _ => None,
            };
            if let Some(field) = field {
                let id = list.objects[object].id;
                let thing = &ctx.things.templates[list.objects[object].template];
                list.fx_events.object_sound(thing, field, id);
            }
        }
        if prev / max > YELLOW_DAMAGE_PERCENT && cur / max < YELLOW_DAMAGE_PERCENT && cur > 0.0 {
            // A 25% chance of the fear voice, at the object's position for
            // its controlling player.
            if ctx.random.inclusive_i32(0, 99) < 25 {
                let thing = &ctx.things.templates[list.objects[object].template];
                if let Some(event) = crate::fx_events::template_sound(thing, "VoiceFear") {
                    let event = event.to_vec();
                    let player = crate::upgrade::controlling_player(list, ctx, object);
                    let position = Some(list.objects[object].position);
                    list.fx_events.push(crate::fx_events::FxEvent::Sound {
                        event,
                        object: None,
                        position,
                        player: Some(player),
                    });
                }
            }
        }
        if cur <= 0.0 && prev > 0.0 {
            if let Some(source) = info.source {
                crate::death::score_the_kill(list, ctx, source, object)?;
            }
            crate::death::on_die(list, ctx, object, info, out)?;
        }
    }
    record_damage_fx(
        list,
        ctx,
        object,
        damage_fx,
        info.damage_type,
        out.dealt,
        info.source,
    );
    if ctx.enable_repulsors
        && kind_of!(
            &ctx.things.templates[list.objects[object].template],
            "CAN_BE_REPULSED"
        )
    {
        set_repulsor_status(list, ctx, object, true);
    }
    retaliate_against_aggressor(list, ctx, object, info)?;
    Ok(out)
}

/// `ActiveBody::shouldRetaliateAgainstAggressor`
/// (`reference/ea-ActiveBody.cpp:730-757`): a damager that is not an
/// airborne target, is an enemy of the object, is within
/// `m_maxRetaliateDistance` measured between the bounding circles, and the
/// object's player is a human. Drones never retaliate.
fn should_retaliate_against_aggressor(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    damager: usize,
) -> bool {
    let d = &list.objects[damager];
    if d.status & status_bit!("AIRBORNE_TARGET") != 0 {
        return false;
    }
    if crate::contain::relationship(list, ctx, damager, object)
        != crate::player::Relationship::Enemies
    {
        return false;
    }
    let max = ctx.ai_data.max_retaliate_distance;
    let (_, distance_sqr) = crate::partition::boundary_distance_2d(list, object, damager, f32::MAX);
    if distance_sqr > max * max {
        return false;
    }
    let player = crate::upgrade::controlling_player(list, ctx, object);
    if ctx.players.players[player].player_type != crate::player::PlayerType::Human {
        return false;
    }
    !kind_of!(
        &ctx.things.templates[list.objects[object].template],
        "DRONE"
    )
}

/// `ActiveBody::shouldRetaliate` (`reference/ea-ActiveBody.cpp:761-791`):
/// a mobile object that is not a drone, that has an AI and is idle, that is
/// not stealthed and undetected, and that is not using an ability.
fn should_retaliate(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    if kind_of!(thing, "CANNOT_RETALIATE")
        || kind_of!(thing, "IMMOBILE")
        || kind_of!(thing, "DRONE")
    {
        return false;
    }
    let Some(module) = crate::pathfind::ai_module(list, object) else {
        return false;
    };
    if !crate::ai::is_idle_now(list, object, module) {
        return false;
    }
    let stealthed = status_bit!("STEALTHED");
    let detected = status_bit!("DETECTED");
    if o.status & stealthed != 0 && o.status & detected == 0 {
        return false;
    }
    o.status & status_bit!("USING_ABILITY") == 0
}

/// `ActiveBody::attemptDamage`'s retaliation tail
/// (`reference/ea-ActiveBody.cpp:688-726`): when the object's controlling
/// player is human and has retaliation mode on, every object of that
/// player (or its allies) within `m_retaliateFriendsRadius` plus the
/// object's bounding circle, in `ITER_FASTEST` order, that
/// [`should_retaliate`] accepts and that can attack the damager, gets an
/// `aiGuardRetaliate` order from the AI against the damager at its own
/// position.
fn retaliate_against_aggressor(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    info: &DamageInfo,
) -> io::Result<()> {
    let Some(damager) = info.source else {
        return Ok(());
    };
    let player = crate::upgrade::controlling_player(list, ctx, object);
    {
        let p = &ctx.players.players[player];
        if !p.retaliation_mode_enabled || p.player_type != crate::player::PlayerType::Human {
            return Ok(());
        }
    }
    if !should_retaliate_against_aggressor(list, ctx, object, damager) {
        return Ok(());
    }
    let distance = ctx.ai_data.retaliate_friends_radius
        + crate::minefield::bounding_circle_radius(&list.objects[object].geometry);
    let position = list.objects[object].position;
    // `PartitionFilterPlayerAffiliation(controllingPlayer, ALLOW_ALLIES,
    // true)` and `PartitionFilterOnMap`.
    let friends =
        crate::partition::objects_in_range_of_position(list, position, distance, |other| {
            let o = &list.objects[other];
            if o.off_map {
                return Ok(false);
            }
            let ally = ctx.players.players[player].get_relationship(ctx.teams, o.team)
                == crate::player::Relationship::Allies;
            Ok(ally || crate::upgrade::controlling_player(list, ctx, other) == player)
        })?;
    for them in friends {
        if !should_retaliate(list, ctx, them) {
            continue;
        }
        let Some(module) = crate::pathfind::ai_module(list, them) else {
            continue;
        };
        if kind_of!(
            &ctx.things.templates[list.objects[them].template],
            "IMMOBILE"
        ) {
            continue;
        }
        if !crate::ai::mood::is_able_to_attack_specific_object(
            list,
            ctx,
            them,
            damager,
            crate::module::CommandSource::Ai,
        )? {
            continue;
        }
        crate::ai::guard::ai_guard_retaliate(
            list,
            ctx,
            them,
            module,
            list.objects[damager].id,
            list.objects[them].position,
            crate::module::CommandSource::Ai,
        )?;
    }
    Ok(())
}

/// `DISABLED_SUBDUED`.
const DISABLED_SUBDUED: usize = 10;

/// `ActiveBody::onSubdualChange`: anything but a projectile is disabled
/// while subdued, with `setDisabled`'s special-power, rider and slave
/// side effects. A container's riders are told to idle; an internet center
/// whose subdual clears tells its `MONEY_HACKER` riders to hack again. A
/// subdued missile is jammed instead.
fn on_subdual_change(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    now_subdued: bool,
) -> io::Result<()> {
    let thing = &ctx.things.templates[list.objects[object].template];
    if kind_of!(thing, "PROJECTILE") {
        // A missile is jammed; the other projectiles ignore it.
        if now_subdued {
            if let Some(module) = crate::projectile::projectile_module(list, ctx, object) {
                if let ModuleState::Ai(ai) = &list.objects[object].modules[module].state {
                    if ai.missile.is_some() {
                        crate::ai::missile::projectile_now_jammed(list, ctx, object, module)?;
                    }
                }
            }
        }
        return Ok(());
    }
    let internet_center = kind_of!(
        &ctx.things.templates[list.objects[object].template],
        "FS_INTERNET_CENTER"
    );
    if now_subdued {
        crate::properties::set_disabled_result(list, object, DISABLED_SUBDUED, ctx)?;
        crate::contain::order_all_passengers_to_idle(list, ctx, object)?;
    } else {
        crate::properties::clear_disabled(list, object, DISABLED_SUBDUED, ctx);
        if internet_center {
            // `ActiveBody.cpp:1295-1300`: any unit inside an internet
            // center is a hacker; order them to hack again.
            crate::contain::order_all_passengers_to_hack_internet(list, ctx, object)?;
        }
    }
    Ok(())
}

/// `Object::notifySubdualDamage`: gaining it, the subdual damage helper
/// waits its heal rate and wakes. The tint is the drawable's.
fn notify_subdual_damage(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    heal_rate: u32,
    amount: f32,
) {
    if amount <= 0.0 {
        return;
    }
    let helper = list.objects[object].modules.iter().position(|m| {
        m.kind == crate::module::ModuleKind::Helper(crate::module::Helper::SubdualDamage)
    });
    let Some(helper) = helper else {
        return;
    };
    list.objects[object].modules[helper].state = ModuleState::SubdualDamageHelper {
        healing_step_countdown: heal_rate as i32,
    };
    wake_module(list, ctx, object, helper, crate::update::UPDATE_SLEEP_NONE);
}

/// `Object::doStatusDamage`: the object's status damage helper, if it has
/// one, sets the status and its wake frame. The helper keeps its own state,
/// so it is taken out for the call and put back.
fn do_status_damage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    status: usize,
    duration: f32,
) -> io::Result<()> {
    let Some(helper) = list.objects[object].modules.iter().position(|m| {
        m.kind == crate::module::ModuleKind::Helper(crate::module::Helper::StatusDamage)
    }) else {
        return Ok(());
    };
    let state = std::mem::replace(
        &mut list.objects[object].modules[helper].state,
        ModuleState::Helper,
    );
    let ModuleState::StatusDamage(mut helper_state) = state else {
        unreachable!("a StatusDamageHelper");
    };
    let delay = helper_state.do_status_damage(list, ctx, object, status, duration)?;
    list.objects[object].modules[helper].state = ModuleState::StatusDamage(helper_state);
    wake_module(list, ctx, object, helper, delay);
    Ok(())
}

/// `StatusDamageHelper::update`: sleep driven, so an update means the
/// timer is ready; clear the status and sleep forever.
pub(crate) fn update_status_damage_helper(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let state = std::mem::replace(
        &mut list.objects[object].modules[module].state,
        ModuleState::Helper,
    );
    let ModuleState::StatusDamage(mut helper) = state else {
        unreachable!("a StatusDamageHelper");
    };
    let sleep = helper.update(list, ctx, object)?;
    list.objects[object].modules[module].state = ModuleState::StatusDamage(helper);
    Ok(sleep)
}

/// `SubdualDamageHelper::update`: every heal rate, its body takes back the
/// heal amount, as unresistable subdual damage; it sleeps once there is
/// none.
pub(crate) fn update_subdual_damage_helper(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    helper: usize,
) -> io::Result<u32> {
    let o = &list.objects[object];
    let data = o
        .body
        .and_then(|b| crate::upgrade::module_data(list, ctx, object, b));
    let (rate, amount) = active_body_module_data(data).map_or((0, 0.0), |d| {
        (d.subdual_damage_heal_rate, d.subdual_damage_heal_amount)
    });
    let countdown = match &mut list.objects[object].modules[helper].state {
        ModuleState::SubdualDamageHelper {
            healing_step_countdown,
        } => healing_step_countdown,
        state => {
            *state = ModuleState::SubdualDamageHelper {
                healing_step_countdown: 0,
            };
            let ModuleState::SubdualDamageHelper {
                healing_step_countdown,
            } = state
            else {
                unreachable!()
            };
            healing_step_countdown
        }
    };
    *countdown -= 1;
    if *countdown > 0 {
        return Ok(crate::update::UPDATE_SLEEP_NONE);
    }
    *countdown = rate as i32;
    let subdual_unresistable = DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == "SUBDUAL_UNRESISTABLE")
        .expect("a damage type");
    attempt_damage(
        list,
        ctx,
        object,
        &DamageInfo {
            damage_type: subdual_unresistable,
            death_type: 0,
            kill: false,
            source: None,
            amount: -amount,
            status_type: 0,
        },
    )?;
    let o = &list.objects[object];
    let any = o.body.is_some_and(|b| {
        matches!(&o.modules[b].state, ModuleState::ActiveBody(body) if body.current_subdual_damage > 0.0)
    });
    Ok(if any {
        crate::update::UPDATE_SLEEP_NONE
    } else {
        crate::update::UPDATE_SLEEP_FOREVER
    })
}

/// Damage modules whose `onHealing` is empty in the original; only
/// `BridgeBehavior`, `BridgeTowerBehavior`, `MinefieldBehavior` and
/// `PoisonedBehavior` override it with behavior.
const EMPTY_ON_HEALING_MODULES: [&[u8]; 22] = [
    b"AutoHealBehavior",
    b"BaseRegenerateUpdate",
    b"BoneFXDamage",
    b"CaveContain",
    b"FireWeaponWhenDamagedBehavior",
    b"FlammableUpdate",
    b"GarrisonContain",
    b"HealContain",
    b"HelixContain",
    b"InternetHackContain",
    b"MobNexusContain",
    b"OpenContain",
    b"OverchargeBehavior",
    b"OverlordContain",
    b"ParachuteContain",
    b"RailedTransportContain",
    b"RiderChangeContain",
    b"SpawnBehavior",
    b"SupplyWarehouseCripplingBehavior",
    b"TransitionDamageFX",
    b"TransportContain",
    b"TunnelContain",
];

/// Damage modules whose `onBodyDamageStateChange` is empty in the
/// original; the others are handled by name in
/// [`on_body_damage_state_change`].
const EMPTY_ON_DAMAGE_STATE_MODULES: [&[u8]; 19] = [
    b"AutoHealBehavior",
    b"BaseRegenerateUpdate",
    b"BridgeTowerBehavior",
    b"CaveContain",
    b"FireWeaponWhenDamagedBehavior",
    b"FlammableUpdate",
    b"HealContain",
    b"InternetHackContain",
    b"MinefieldBehavior",
    b"MobNexusContain",
    b"OpenContain",
    b"OverchargeBehavior",
    b"ParachuteContain",
    b"PoisonedBehavior",
    b"RailedTransportContain",
    b"RiderChangeContain",
    b"SpawnBehavior",
    b"TransportContain",
    b"TunnelContain",
];

/// `Object::attemptHealing` with `ActiveBody::attemptHealing`: healing
/// from the source; an inactive body takes none, nor does an
/// effectively dead object other than a bridge or its towers. The armor
/// scales it ([`adjust_damage`]); a positive amount raises the health
/// ([`internal_change_health`]) and is the last damage, at this frame,
/// as is the last healing. Damage modules hear of the health rising and
/// of a new damage state ([`on_body_damage_state_change`]). The damage
/// effects are the client's.
pub fn attempt_healing(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    amount: f32,
    source: Option<usize>,
) -> io::Result<()> {
    let source_id = source.map_or(crate::object::INVALID_ID, |s| list.objects[s].id);
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let Some(ModuleState::ActiveBody(body)) = o.body.map(|m| &o.modules[m].state) else {
        return Ok(());
    };
    let bridge = kind_of!(thing, "BRIDGE") || kind_of!(thing, "BRIDGE_TOWER");
    if !bridge && o.effectively_dead {
        return Ok(());
    }
    let healing = DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == "HEALING")
        .expect("the healing damage type");
    let amount = adjust_damage(thing, ctx.armors, body.armor_set_flags, healing, amount);
    let damage_fx = find_armor_template_set(thing, body.armor_set_flags).and_then(|s| s.damage_fx);
    if amount <= 0.0 {
        record_damage_fx(list, ctx, object, damage_fx, healing, 0.0, source);
        return Ok(());
    }
    let old_state = body.damage_state;
    let o = &mut list.objects[object];
    // A positive amount leaves positive health, which is never rubble.
    let _ = internal_change_health(o, thing, &ctx.body, amount);
    let body = active_body(o).expect("an active body");
    body.last_damage_source = source_id;
    body.last_damage_type = healing;
    body.last_damage_timestamp = ctx.frame;
    body.last_damage_cleared = false;
    body.last_healing_timestamp = ctx.frame;
    let (raised, changed) = (
        body.current_health > body.prev_health,
        body.damage_state != old_state,
    );
    if raised {
        for (module, name) in damage_modules(list, ctx, object) {
            if EMPTY_ON_HEALING_MODULES.contains(&name.as_slice()) {
                continue;
            }
            match crate::upgrade::module_data(list, ctx, object, module) {
                Some(ModuleData::BridgeBehavior(_)) => {
                    crate::bridge::on_healing(list, ctx, object, amount, source)?;
                }
                _ if name == b"BridgeTowerBehavior" => {
                    crate::bridge::tower_on_healing(list, ctx, object, amount, source)?;
                }
                Some(ModuleData::PoisonedBehavior(_)) => {
                    crate::poison::on_healing(list, ctx, object, module);
                }
                Some(ModuleData::MinefieldBehavior(d)) => {
                    crate::minefield::on_damage(list, ctx, object, module, d, healing, source)?;
                }
                // Every stock damage module is handled above or listed as
                // empty; this catches a module outside the registry.
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "a damage module's healing callback is not ported",
                    ));
                }
            }
        }
    }
    if changed {
        let new_state = damage_state(list, object);
        on_body_damage_state_change(list, ctx, object, old_state, new_state, source)?;
    }
    record_damage_fx(list, ctx, object, damage_fx, healing, amount, source);
    Ok(())
}

/// `ActiveBody::doDamageFX`, noted for the client: the body's
/// `m_curDamageFX` (its armor set's `DamageFX`; none plays nothing), the
/// damage type, the damage dealt and the source. The throttle and the
/// list played are the client's; the logic never reads the record.
fn record_damage_fx(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    damage_fx: Option<iron_dunes_core::name_key::NameKey>,
    damage_type: usize,
    amount: f32,
    source: Option<usize>,
) {
    let Some(damage_fx) = damage_fx else {
        return;
    };
    let event = crate::fx_events::FxEvent::DamageFx {
        object: list.objects[object].id,
        damage_fx,
        damage_type,
        amount,
        source: source.map(|s| list.objects[s].id),
        source_veterancy: source.map(|s| list.objects[s].veterancy_level),
        position: list.objects[object].position,
        player: crate::upgrade::controlling_player(list, ctx, object),
    };
    list.fx_events.push(event);
}

/// `SupplyWarehouseCripplingBehavior::update`: the suppression has already
/// passed by sleeping the module, so heal `SelfHealAmount` now, then sleep
/// `SelfHealDelay` before the next heal; once at full health, sleep
/// forever until damaged again.
pub(crate) fn update_supply_warehouse_crippling(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let (amount, delay) = match crate::upgrade::module_data(list, ctx, object, module) {
        Some(ModuleData::SupplyWarehouseCripplingBehavior(d)) => {
            (d.self_heal_amount, d.self_heal_delay)
        }
        _ => unreachable!("a SupplyWarehouseCripplingBehavior"),
    };
    attempt_healing(list, ctx, object, amount, None)?;
    let o = &list.objects[object];
    let (health, max) = match o.body.map(|m| &o.modules[m].state) {
        Some(ModuleState::ActiveBody(body)) => (body.current_health, body.max_health),
        _ => (0.0, 0.0),
    };
    Ok(if health == max {
        crate::update::UPDATE_SLEEP_FOREVER
    } else {
        delay
    })
}

fn not_ported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

/// What `getLocalEffectPos` draws from the logic stream: at a named bone,
/// nothing; at one of a set of bones, one of them is picked.
fn draw_local_effect_pos(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    loc: &iron_dunes_data::module::FxLocInfo,
) -> io::Result<Option<[f32; 3]>> {
    if !loc.is_bone {
        return Ok(Some(loc.loc));
    }
    if loc.random_bone {
        return local_effect_pos(list, ctx, object, loc).map(Some);
    }
    Ok(None)
}

/// `getLocalEffectPos`: at a named bone, or at one picked of a set of them;
/// without the bone, the place the data gives.
fn local_effect_pos(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    loc: &iron_dunes_data::module::FxLocInfo,
) -> io::Result<[f32; 3]> {
    if loc.is_bone {
        let (start, max) = if loc.random_bone { (1, 32) } else { (0, 1) };
        let bones =
            crate::art::pristine_bone_transforms(list, ctx, object, &loc.bone_name, start, max)?;
        if !bones.is_empty() {
            let pick = if loc.random_bone {
                ctx.random.inclusive_i32(0, bones.len() as i32 - 1) as usize
            } else {
                0
            };
            return Ok(bones[pick].translation());
        }
    }
    Ok(loc.loc)
}

/// `TransitionDamageFX::onBodyDamageStateChange`: going to a worse state,
/// each slot of the new state plays its effects, as the last damage's type
/// allows them. They are the client's, but for what they draw from the
/// logic stream for their places (a particle system's only as the retail
/// game keeps it), but for an object creation list, whose target is the
/// source of the damage state change's own `DamageInfo` (not necessarily
/// the body's retained last damage source) when it still exists.
fn transition_damage_fx(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    data: &iron_dunes_data::module::TransitionDamageFxModuleData,
    old_state: usize,
    new_state: usize,
    damage_source: Option<usize>,
) -> io::Result<()> {
    if new_state <= old_state {
        return Ok(());
    }
    let o = &list.objects[object];
    let Some(ModuleState::ActiveBody(body)) = o.body.map(|m| &o.modules[m].state) else {
        return Ok(());
    };
    let damage_type = body.last_damage_type;
    let source = damage_source;
    let allows = |types: u64| types & (1u64 << damage_type) != 0;
    for i in 0..iron_dunes_data::module::DAMAGE_MODULE_MAX_FX {
        let fx = &data.fx_list[new_state][i];
        if let Some(effect) = fx.effect.filter(|_| allows(data.damage_fx_types)) {
            let local = draw_local_effect_pos(list, ctx, object, &fx.loc_info)?;
            let (id, position) = (list.objects[object].id, list.objects[object].position);
            list.fx_events
                .push(crate::fx_events::FxEvent::TransitionFx {
                    object: id,
                    position,
                    fx: effect,
                    state: new_state,
                    slot: i,
                    local,
                });
        }
        let ocl = &data.ocl[new_state][i];
        if let Some(source) =
            source.filter(|_| ocl.effect.is_some() && allows(data.damage_ocl_types))
        {
            let local = local_effect_pos(list, ctx, object, &ocl.loc_info)?;
            let pos = crate::art::object_transform(list, object).bone_pos_to_world_retail(local);
            let target = list.objects[source].position;
            crate::ocl::create_at(list, ctx, ocl.effect, object, pos, Some(target), None)?;
        }
        let particle = &data.particle_system[new_state][i];
        if !particle.effect.is_empty() && allows(data.damage_particle_types) {
            let local = draw_local_effect_pos(list, ctx, object, &particle.loc_info)?;
            let id = list.objects[object].id;
            list.fx_events
                .push(crate::fx_events::FxEvent::TransitionParticles {
                    object: id,
                    state: new_state,
                    slot: i,
                    local,
                });
        }
    }
    Ok(())
}

/// `ActiveBody::setDamageState` of another object: its health goes to just
/// under the state's threshold, and it takes the state, telling no module.
pub(crate) fn set_damage_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    state: usize,
) -> io::Result<()> {
    let thing = &ctx.things.templates[list.objects[object].template];
    let globals = &ctx.body;
    let o = &mut list.objects[object];
    let Some(body) = active_body(o) else {
        return Ok(());
    };
    let ratio = match state {
        0 => 1.0,
        1 => globals.unit_damaged_thresh,
        2 => globals.unit_really_damaged_thresh,
        _ => 0.0,
    };
    let desired = (body.max_health * ratio - 1.0).max(0.0);
    let delta = desired - body.current_health;
    let rubble = internal_change_health(o, thing, globals, delta);
    reclassify_rubble(list, ctx, object, rubble)?;
    // `setDamageState` calls `setCorrectDamageState` again after
    // `internalChangeHealth` (`reference/community-ActiveBody.cpp:257-259`).
    reclassify_rubble(list, ctx, object, rubble)
}

/// The damage modules' `onBodyDamageStateChange`, in order. An Overlord's
/// rider follows its state, short of rubble; a Helix's portable structure
/// does too; a garrison orders its riders out when really
/// damaged, unless it stays garrisonable until destroyed; a warehouse's
/// dock is crippled while really damaged. `damage_source` is the callback's
/// own `DamageInfo` source, which `TransitionDamageFX` aims its OCLs at.
fn on_body_damage_state_change(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    old_state: u8,
    new_state: u8,
    damage_source: Option<usize>,
) -> io::Result<()> {
    let (old_state, new_state) = (usize::from(old_state), usize::from(new_state));
    const RUBBLE: usize = 3;
    const REALLY_DAMAGED: usize = 2;
    for (module, name) in damage_modules(list, ctx, object) {
        if EMPTY_ON_DAMAGE_STATE_MODULES.contains(&name.as_slice()) {
            continue;
        }
        let riders = || -> Vec<usize> { list.riders_of(object) };
        match name.as_slice() {
            b"BoneFXDamage" => {
                crate::bonefx::change_body_damage_state(list, ctx, object, new_state);
            }
            b"TransitionDamageFX" => {
                let data = crate::upgrade::module_data(list, ctx, object, module);
                let Some(ModuleData::TransitionDamageFx(data)) = data else {
                    unreachable!("a TransitionDamageFX");
                };
                transition_damage_fx(list, ctx, object, data, old_state, new_state, damage_source)?;
            }
            b"OverlordContain" => {
                let riders = riders();
                if new_state != RUBBLE && riders.len() == 1 {
                    set_damage_state(list, ctx, riders[0], new_state)?;
                }
            }
            b"HelixContain" => {
                // `HelixContain::onBodyDamageStateChange`: the portable
                // structure it carries follows its state, short of rubble.
                if new_state != RUBBLE {
                    if let Some(portable) = crate::contain::helix_portable_structure(list, object) {
                        set_damage_state(list, ctx, portable, new_state)?;
                    }
                }
            }
            b"BridgeBehavior" => {
                crate::bridge::on_body_damage_state_change(
                    list, ctx, object, module, old_state, new_state,
                )?;
            }
            b"SupplyWarehouseCripplingBehavior" => {
                // `startCrippledEffects` on entering REALLY_DAMAGED, and
                // `stopCrippledEffects` on leaving it.
                if new_state == REALLY_DAMAGED {
                    crate::dock::set_crippled(list, object, true);
                } else if old_state == REALLY_DAMAGED {
                    crate::dock::set_crippled(list, object, false);
                }
            }
            b"GarrisonContain" => {
                let thing = &ctx.things.templates[list.objects[object].template];
                if new_state == REALLY_DAMAGED
                    && !kind_of!(thing, "GARRISONABLE_UNTIL_DESTROYED")
                    && !riders().is_empty()
                {
                    crate::contain::order_all_passengers_to_exit(list, ctx, object, false)?;
                }
            }
            // Every stock damage module is handled above or listed as
            // empty; this catches a module outside the registry.
            name => {
                return Err(not_ported(&format!(
                    "the damage state callback of {} is not ported",
                    String::from_utf8_lossy(name)
                )));
            }
        }
    }
    Ok(())
}

/// `getFrontCrushed` and `getBackCrushed`: never, for a body with no health.
pub(crate) fn crushed(object: &Object) -> (bool, bool) {
    match object.body.map(|m| &object.modules[m].state) {
        Some(ModuleState::ActiveBody(body)) => (body.front_crushed, body.back_crushed),
        _ => (false, false),
    }
}

/// `setFrontCrushed` and `setBackCrushed`.
pub(crate) fn set_crushed(object: &mut Object, front: bool, back: bool) {
    if let Some(body) = active_body(object) {
        body.front_crushed = front;
        body.back_crushed = back;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        initial_health_factor, EMPTY_ON_DAMAGE_MODULES, EMPTY_ON_DAMAGE_STATE_MODULES,
        EMPTY_ON_HEALING_MODULES, MODULEINTERFACE_DAMAGE,
    };
    use iron_dunes_data::module::MODULES;

    /// `setInitialHealth`'s factor rounds like retail's multiply by `0.01f`:
    /// a 99999-health nexus aggregated to 98% (replay 00-03-45 frame 13297).
    #[test]
    fn initial_health_factor_multiplies_by_the_rounded_reciprocal() {
        assert_eq!(initial_health_factor(98).to_bits(), 0x3F7A_E147);
        assert_eq!((initial_health_factor(98) * 99999.0).to_bits(), 0x47BF_6782);
        assert_eq!(initial_health_factor(100), 1.0);
    }

    /// The stock damage modules whose `onDamage` does something. All are
    /// handled in [`super::on_damage`].
    const ON_DAMAGE_MODULES: [&[u8]; 10] = [
        b"AutoHealBehavior",
        b"BaseRegenerateUpdate",
        b"BridgeBehavior",
        b"BridgeTowerBehavior",
        b"FireWeaponWhenDamagedBehavior",
        b"FlammableUpdate",
        b"MinefieldBehavior",
        b"PoisonedBehavior",
        b"SpawnBehavior",
        b"SupplyWarehouseCripplingBehavior",
    ];

    /// The stock damage modules whose `onBodyDamageStateChange` does
    /// something. All are handled in [`super::on_body_damage_state_change`].
    const ON_DAMAGE_STATE_MODULES: [&[u8]; 7] = [
        b"BoneFXDamage",
        b"BridgeBehavior",
        b"GarrisonContain",
        b"HelixContain",
        b"OverlordContain",
        b"SupplyWarehouseCripplingBehavior",
        b"TransitionDamageFX",
    ];

    /// The stock damage modules whose `onHealing` does something, handled
    /// in [`super::attempt_healing`].
    const ON_HEALING_MODULES: [&[u8]; 4] = [
        b"BridgeBehavior",
        b"BridgeTowerBehavior",
        b"MinefieldBehavior",
        b"PoisonedBehavior",
    ];

    /// Every module `ModuleFactory` registers with `DamageModuleInterface`
    /// must be either handled or known empty, so the callbacks' catch-all
    /// guards only a module outside the stock registry.
    #[test]
    fn every_stock_damage_module_is_classified() {
        for module in MODULES
            .iter()
            .filter(|m| m.interfaces & MODULEINTERFACE_DAMAGE != 0)
        {
            let name = module.name.as_bytes();
            assert!(
                EMPTY_ON_DAMAGE_MODULES.contains(&name) || ON_DAMAGE_MODULES.contains(&name),
                "{} has no onDamage classification",
                module.name
            );
            assert!(
                EMPTY_ON_DAMAGE_STATE_MODULES.contains(&name)
                    || ON_DAMAGE_STATE_MODULES.contains(&name),
                "{} has no damage-state callback classification",
                module.name
            );
            assert!(
                EMPTY_ON_HEALING_MODULES.contains(&name) || ON_HEALING_MODULES.contains(&name),
                "{} has no healing callback classification",
                module.name
            );
        }
    }
}
