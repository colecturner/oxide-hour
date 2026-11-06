// Based on EA's Object.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Object::updateObjValuesFromMapProperties`, which a new game runs on
//! each object made from the map, and the script status and disabledness
//! it sets.
use crate::body::{self, MaxHealthChange};
use crate::dict::{ascii, boolean, int, real};
use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::{set_veterancy_level, NewObjectContext, ObjectList, DISABLED_COUNT};
use crate::upgrade::{controlling_player, give_upgrade, module_data, template_mask};
use iron_dunes_core::dict::Dict;
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::player_template::VETERANCY_NAMES;
use std::io;

/// `ObjectScriptStatusBit`.
pub const OBJECT_STATUS_SCRIPT_DISABLED: u32 = 0x01;
pub const OBJECT_STATUS_SCRIPT_UNPOWERED: u32 = 0x02;
pub const OBJECT_STATUS_SCRIPT_UNSELLABLE: u32 = 0x04;
pub const OBJECT_STATUS_SCRIPT_UNSTEALTHED: u32 = 0x08;
pub const OBJECT_STATUS_SCRIPT_TARGETABLE: u32 = 0x10;

/// `DISABLED_HELD`, `DISABLED_SCRIPT_DISABLED` and
/// `DISABLED_SCRIPT_UNDERPOWERED`.
pub const DISABLED_HELD: usize = 3;
pub const DISABLED_SCRIPT_DISABLED: usize = 11;
pub const DISABLED_SCRIPT_UNDERPOWERED: usize = 12;
const _: () = assert!(DISABLED_SCRIPT_UNDERPOWERED < DISABLED_COUNT);

/// `FOREVER`, the frame `setDisabled` disables until.
pub const FOREVER: u32 = 0x3fff_ffff;

/// `OBJECT_STATUS_UNSELECTABLE`.
const OBJECT_STATUS_UNSELECTABLE: u128 = 1 << 4;

/// `updateObjValuesFromMapProperties`, after the object is positioned:
/// its script name, the body's maximum and initial health (a percentage)
/// and indestructibility, the veterancy level of a trainable object, the
/// AI module's attitude and recruitability, selectability, the script
/// status bits (disabling an object as scripts do), the vision and
/// shroud clearing ranges (negative ones made 0), and the upgrades named
/// `objectGrantUpgrade0` on, given until a name is missing or empty. A
/// stopping distance sets the current locomotor's close enough distance,
/// which needs the pathfinder to choose and is not ported (the stock maps
/// give only 0, which is ignored as below 0.5). The drawable's time of
/// day and weather are kept for its model condition; its ambient sound
/// is a client effect.
pub fn update_obj_values_from_map_properties(
    list: &mut ObjectList,
    index: usize,
    properties: &Dict,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let thing = &ctx.things.templates[list.objects[index].template];
    let mut key = |name: &[u8]| ctx.name_keys.name_to_key(name);
    let name = ascii(properties, key(b"objectName"));
    let max_hps = int(properties, key(b"objectMaxHPs"));
    let initial_health = int(properties, key(b"objectInitialHealth"));
    let veterancy = int(properties, key(b"objectVeterancy"));
    let aggressiveness = int(properties, key(b"objectAggressiveness"));
    let recruitable = boolean(properties, key(b"objectRecruitableAI"));
    let selectable = boolean(properties, key(b"objectSelectable"));
    let _stopping_distance = real(properties, key(b"objectStoppingDistance"));
    let enabled = boolean(properties, key(b"objectEnabled"));
    let powered = boolean(properties, key(b"objectPowered"));
    let indestructible = boolean(properties, key(b"objectIndestructible"));
    let unsellable = boolean(properties, key(b"objectUnsellable"));
    let targetable = boolean(properties, key(b"objectTargetable"));
    let visual_range = int(properties, key(b"objectVisualRange"));
    let shroud_clearing = int(properties, key(b"objectShroudClearingDistance"));

    let object = &mut list.objects[index];
    if let Some(name) = name {
        object.name = name;
    }
    if let Some(max) = max_hps.filter(|&max| max >= 0) {
        let change = MaxHealthChange::SameCurrentHealth;
        body::set_max_health(object, thing, &ctx.body, max as f32, change);
    }
    if let Some(percent) = initial_health {
        body::set_initial_health(object, thing, &ctx.body, percent);
    }
    if let Some(level) = veterancy {
        if thing.is_trainable {
            let level = usize::try_from(level)
                .ok()
                .filter(|&l| l < VETERANCY_NAMES.len())
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "a bad objectVeterancy")
                })?;
            set_veterancy_level(list, index, level, ctx)?;
        }
    }
    let object = &mut list.objects[index];
    let ai = object
        .modules
        .iter_mut()
        .rev()
        .find_map(|m| match &mut m.state {
            ModuleState::Ai(ai) => Some(ai),
            _ => None,
        });
    if let Some(ai) = ai {
        if let Some(attitude) = aggressiveness {
            ai.attitude = attitude;
        }
        if let Some(recruitable) = recruitable {
            ai.is_recruitable = recruitable;
        }
    }
    if let Some(selectable) = selectable {
        let is_selectable = is_kind_of(thing, "ALWAYS_SELECTABLE")
            || (object.is_selectable
                && object.status & OBJECT_STATUS_UNSELECTABLE == 0
                && !object.effectively_dead);
        if selectable != is_selectable {
            object.is_selectable = selectable;
        }
    }
    if let Some(enabled) = enabled {
        set_script_status(list, index, OBJECT_STATUS_SCRIPT_DISABLED, !enabled, ctx);
    }
    if let Some(powered) = powered {
        set_script_status(list, index, OBJECT_STATUS_SCRIPT_UNPOWERED, !powered, ctx);
    }
    if let Some(indestructible) = indestructible {
        body::set_indestructible(list, ctx, index, indestructible);
    }
    if let Some(unsellable) = unsellable {
        set_script_status(
            list,
            index,
            OBJECT_STATUS_SCRIPT_UNSELLABLE,
            unsellable,
            ctx,
        );
    }
    if let Some(targetable) = targetable {
        set_script_status(
            list,
            index,
            OBJECT_STATUS_SCRIPT_TARGETABLE,
            targetable,
            ctx,
        );
    }
    let object = &mut list.objects[index];
    if let Some(range) = visual_range {
        object.vision_range = range.max(0) as f32;
    }
    if let Some(range) = shroud_clearing {
        object.shroud_clearing_range = range.max(0) as f32;
    }

    // Each key is made from its number as it is asked for.
    for n in 0.. {
        let key = ctx
            .name_keys
            .name_to_key(format!("objectGrantUpgrade{n}").as_bytes());
        let Some(name) = ascii(properties, key) else {
            break;
        };
        if let Some(upgrade) = ctx.upgrades.find(&name, ctx.name_keys) {
            give_upgrade(list, index, template_mask(upgrade), ctx)?;
        }
        if name.is_empty() {
            break;
        }
    }
    let time = int(properties, ctx.name_keys.name_to_key(b"objectTime"));
    let weather = int(properties, ctx.name_keys.name_to_key(b"objectWeather"));
    let object = &mut list.objects[index];
    crate::art::apply_object_time_and_weather(&mut object.time_and_weather, time, weather);
    Ok(())
}

/// `setScriptStatus`: a change of the disabled or unpowered bit disables or
/// clears the object's disabledness as scripts do. The partition's update is
/// not ported.
pub(crate) fn set_script_status(
    list: &mut ObjectList,
    index: usize,
    bit: u32,
    set: bool,
    ctx: &mut NewObjectContext<'_>,
) {
    let object = &mut list.objects[index];
    let old = object.script_status;
    if set {
        object.script_status |= bit;
    } else {
        object.script_status &= !bit;
    }
    let changed = old ^ object.script_status;
    for (bit, disabled) in [
        (OBJECT_STATUS_SCRIPT_DISABLED, DISABLED_SCRIPT_DISABLED),
        (OBJECT_STATUS_SCRIPT_UNPOWERED, DISABLED_SCRIPT_UNDERPOWERED),
    ] {
        if changed & bit != 0 {
            if set {
                set_disabled(list, index, disabled, ctx);
            } else {
                clear_disabled(list, index, disabled, ctx);
            }
        }
    }
}

/// `setDisabledUntil`, until `FOREVER`: a new disabledness pauses every
/// special-power countdown (never for `DISABLED_HELD`), the container's
/// `friend_getRider` takes the same disabledness, and a spawner idles
/// then passes it to its live slaves. The first disabledness of all runs
/// `onDisabledEdge`. Not ported: the drawable's tint and what an unmanned
/// vehicle loses; none of the types used yet plays a sound.
pub fn set_disabled(
    list: &mut ObjectList,
    index: usize,
    disabled: usize,
    ctx: &mut NewObjectContext<'_>,
) {
    // `setDisabled` is void in the original. Only a slave's unported
    // `aiIdle` can fail, so callers that can report it use the result.
    let _ = set_disabled_result(list, index, disabled, ctx);
}

/// [`set_disabled`]'s fallible form: the disabledness is applied even if
/// a slave cannot idle, and the first such error is returned.
pub(crate) fn set_disabled_result(
    list: &mut ObjectList,
    index: usize,
    disabled: usize,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let mut error = None;
    let edge = list.objects[index].disabled_mask == 0;
    if list.objects[index].disabled_till_frame[disabled] != FOREVER {
        if disabled != DISABLED_HELD && list.objects[index].disabled_mask & (1 << disabled) == 0 {
            crate::special_power::pause_all_special_powers(list, ctx, index, true);
        }
        let object = &mut list.objects[index];
        object.disabled_till_frame[disabled] = FOREVER;
        if FOREVER > ctx.frame {
            object.disabled_mask |= 1 << disabled;
        } else {
            object.disabled_mask &= !(1 << disabled);
        }
        if let Some(rider) = first_contained_rider(list, ctx, index) {
            if let Err(e) = set_disabled_result(list, rider, disabled, ctx) {
                error.get_or_insert(e);
            }
        }
        if is_kind_of(
            &ctx.things.templates[list.objects[index].template],
            "SPAWNS_ARE_THE_WEAPONS",
        ) {
            for slave in live_slaves(list, index) {
                // `orderSlavesDisabledUntil`: `aiIdle(CMD_FROM_AI)` first.
                if let Err(e) = crate::ai_player::ai_idle(list, ctx, slave) {
                    error.get_or_insert(e);
                }
                if let Err(e) = set_disabled_result(list, slave, disabled, ctx) {
                    error.get_or_insert(e);
                }
            }
        }
    }
    if edge && list.objects[index].disabled_mask != 0 {
        on_disabled_edge(list, index, ctx, true);
    }
    match error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// `Object::clearDisabled`: a disabledness that was set unpauses every
/// special-power countdown (never for `DISABLED_HELD`), clears the first
/// contained rider when the disabledness was forever, and clears a
/// spawner's live slaves. What is disabled by the type no longer is; if
/// that leaves nothing, the edge.
pub fn clear_disabled(
    list: &mut ObjectList,
    index: usize,
    disabled: usize,
    ctx: &mut NewObjectContext<'_>,
) {
    if list.objects[index].disabled_mask & (1 << disabled) == 0 {
        return;
    }
    if disabled != DISABLED_HELD {
        crate::special_power::pause_all_special_powers(list, ctx, index, false);
    }
    if list.objects[index].disabled_till_frame[disabled] == FOREVER {
        if let Some(rider) = first_contained_rider(list, ctx, index) {
            clear_disabled(list, rider, disabled, ctx);
        }
    }
    if is_kind_of(
        &ctx.things.templates[list.objects[index].template],
        "SPAWNS_ARE_THE_WEAPONS",
    ) {
        for slave in live_slaves(list, index) {
            clear_disabled(list, slave, disabled, ctx);
        }
    }
    let object = &mut list.objects[index];
    object.disabled_till_frame[disabled] = 0;
    object.disabled_mask &= !(1 << disabled);
    if object.disabled_mask == 0 {
        on_disabled_edge(list, index, ctx, false);
    }
}

/// `ContainModuleInterface::friend_getRider` of the object's first
/// container module: the base `OpenContain` returns null, and only
/// `OverlordContain` and `RiderChangeContain` override it to their first
/// rider and `HelixContain` to its portable structure. A garrison,
/// transport or internet center therefore has no rider here.
fn first_contained_rider(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    index: usize,
) -> Option<usize> {
    for module in 0..list.objects[index].modules.len() {
        let Some(data) = module_data(list, ctx, index, module) else {
            continue;
        };
        let contained = match data {
            ModuleData::OverlordContain(_) => match &list.objects[index].modules[module].state {
                ModuleState::Overlord(contain) => Some(&contain.contained),
                _ => None,
            },
            ModuleData::RiderChangeContain(_) => match &list.objects[index].modules[module].state {
                ModuleState::Transport(contain) => Some(&contain.contained),
                _ => None,
            },
            ModuleData::HelixContain(_) => {
                let contained = match &list.objects[index].modules[module].state {
                    ModuleState::Transport(contain) => &contain.contained,
                    _ => return None,
                };
                // `m_portableStructureID`, which the port does not keep:
                // only a portable structure can be the helix's rider.
                return contained.iter().copied().find(|&rider| {
                    is_kind_of(
                        &ctx.things.templates[list.objects[rider].template],
                        "PORTABLE_STRUCTURE",
                    )
                });
            }
            // These keep `OpenContain::friend_getRider`'s null.
            ModuleData::OpenContain(_)
            | ModuleData::GarrisonContain(_)
            | ModuleData::TransportContain(_)
            | ModuleData::HealContain(_)
            | ModuleData::InternetHackContain(_)
            | ModuleData::MobNexusContain(_)
            | ModuleData::TunnelContain(_)
            | ModuleData::ParachuteContain(_)
            | ModuleData::CaveContain(_) => return None,
            _ => continue,
        };
        return contained.and_then(|contained| contained.first().copied());
    }
    None
}

/// `SpawnBehaviorInterface`'s `m_spawnIDs`, as objects still in the list.
fn live_slaves(list: &ObjectList, index: usize) -> Vec<usize> {
    list.objects[index]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            ModuleState::Spawn(spawn) => Some(
                spawn
                    .spawn_ids
                    .iter()
                    .filter_map(|&id| list.find(id))
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default()
}

/// `onDisabledEdge`: an upgraded `RadarUpgrade` (the first one) takes its
/// radar from the controlling player, or gives it back. A producer's power
/// stops counting, or counts again, with a power plant's upgrade (no
/// overcharge is active yet). Not ported: the modules' own edge (only
/// `SpyVisionUpdate`'s, which is not active yet) and a dozer's task.
fn on_disabled_edge(
    list: &mut ObjectList,
    index: usize,
    ctx: &mut NewObjectContext<'_>,
    becoming_disabled: bool,
) {
    ctx.name_keys.name_to_key(b"RadarUpgrade");
    let thing = &ctx.things.templates[list.objects[index].template];
    let object = &list.objects[index];
    let radar = object.modules.iter().position(|m| {
        matches!(m.kind, crate::module::ModuleKind::Behavior(i)
            if thing.behavior_modules[i].name == b"RadarUpgrade")
    });
    if let Some(radar) = radar {
        let executed = object.modules[radar]
            .upgrade
            .as_ref()
            .is_some_and(|u| u.executed);
        if let (true, Some(ModuleData::RadarUpgrade(d))) =
            (executed, module_data(list, ctx, index, radar))
        {
            let player = controlling_player(list, ctx, index);
            if becoming_disabled {
                ctx.players.players[player].remove_radar(d.is_disable_proof);
            } else {
                ctx.players.players[player].add_radar(d.is_disable_proof);
            }
        }
    }
    if thing.energy_production > 0 {
        ctx.name_keys.name_to_key(b"PowerPlantUpgrade");
        ctx.name_keys.name_to_key(b"OverchargeBehavior");
        let object = &list.objects[index];
        let upgraded = object.modules.iter().any(|m| {
            matches!(m.kind, crate::module::ModuleKind::Behavior(i)
                if thing.behavior_modules[i].name == b"PowerPlantUpgrade")
                && m.upgrade.as_ref().is_some_and(|u| u.executed)
        });
        let power = thing.energy_production + if upgraded { thing.energy_bonus } else { 0 };
        let player = controlling_player(list, ctx, index);
        crate::energy::adjust_power(list, ctx, player, power, !becoming_disabled);
    }
}
