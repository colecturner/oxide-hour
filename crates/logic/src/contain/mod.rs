// Based on EA's OverlordContain.cpp, TransportContain.cpp, OpenContain.cpp,
// TunnelContain.cpp, Object.cpp and Thing.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Containers: objects that hold other objects (riders). Retail builds
//! them as a class tree under `OpenContain` (`TransportContain`,
//! `GarrisonContain`, `TunnelContain`, `CaveContain`, `HealContain`,
//! `OverlordContain`, `HelixContain`, `RiderChangeContain`, ...); here
//! each container's state lives in its contain module
//! ([`TransportContain`], [`GarrisonState`], [`CaveState`]) and the
//! functions pick the class's behaviour by the module's kind.
//!
//! This file holds the shared state and accessors, relationships and
//! passengers firing. The rest, by stage:
//! - `payload`: what a container makes for itself when created;
//! - `query`: what may enter and how many fit, and the client's pips;
//! - `enter`: adding riders, including by collision;
//! - `fire_points`: riders put at fire points (`redeployOccupants`);
//! - `transport`: `TransportContain::update`;
//! - `exit`: the door and riders leaving;
//! - `remove`: riders taken out and where they land;
//! - `die`: a container dying or taking damage;
//! - `orders`: orders to all riders, and capture;
//! - `overlord`, `cave`, `tunnel`, `heal`, `garrison`: one container class
//!   each.
use crate::ai::locomotion::{
    current_locomotor_surfaces, valid_movement_terrain, valid_movement_terrain_on_layer,
};
use crate::ai::moving::{ai_follow_path, ai_move_to_position};
use crate::ai::{apply_motive_force, layer_height};
use crate::art::{condition_bit, model_condition};
use crate::art::{
    object_transform, pristine_bone_transforms, single_logical_bone_position_on_turret, Matrix3D,
};
use crate::body::{attempt_damage, DamageInfo};
use crate::death::{is_die_applicable, kill};
use crate::destroy::destroy_object;
use crate::game_logic::is_kind_of;
use crate::minefield::bounding_circle_radius;
use crate::module::{CommandSource, ModuleKind, ModuleState};
use crate::object::{find_weapon_template_set, set_veterancy_level_quietly};
use crate::object::{
    new_object, set_layer, set_orientation, set_position, set_transform_matrix, NewObjectContext,
    ObjectId, ObjectList,
};
use crate::partition::{handle_partition_cell_maintenance, register_object, unregister_object};
use crate::pathfind::destination::adjust_to_possible_destination;
use crate::pathfind::{
    add_object_to_pathfind_map, ai_module, remove_unit_from_pathfind_map, update_goal,
    PATHFIND_CELL_SIZE_F,
};
use crate::physics::{physics_module, set_pitch_yaw_roll_rates, ALLOW_TO_FALL, DISABLED_UNMANNED};
use crate::player::{Relationship, TunnelTracker};
use crate::properties::{clear_disabled, set_disabled, DISABLED_HELD};
use crate::terrain::ground_height;
use crate::update::UPDATE_SLEEP_NONE;

/// `ATTITUDE_AGGRESSIVE`.
const ATTITUDE_AGGRESSIVE: i32 = 2;
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_core::xfer::{Xfer, XferMode, XferVersion};
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::module::{
    GarrisonContainModuleData, HealContainModuleData, HelixContainModuleData, ModuleData,
    OpenContainModuleData, OverlordContainModuleData, RiderChangeContainModuleData, RiderInfo,
    TransportContainModuleData, TunnelContainModuleData, MODEL_CONDITION_NAMES,
};
use iron_dunes_data::thing::WEAPON_SET_NAMES;
use iron_dunes_data::weapon::WeaponTemplate;
use std::io;

mod cave;
mod die;
mod enter;
mod exit;
mod fire_points;
mod garrison;
mod heal;
mod orders;
mod overlord;
mod payload;
mod query;
mod remove;
mod transport;
mod tunnel;

pub use cave::*;
pub(crate) use die::*;
pub use enter::*;
pub(crate) use exit::*;
pub(crate) use fire_points::*;
pub use garrison::*;
pub(crate) use heal::*;
pub use orders::*;
pub(crate) use overlord::*;
pub(crate) use payload::*;
pub use query::*;
pub(crate) use remove::*;
pub(crate) use transport::*;
pub use tunnel::*;

/// `BODY_REALLYDAMAGED` and `WEAPONBONUSCONDITION_GARRISONED`.
const BODY_REALLY_DAMAGED: u8 = 2;
const WEAPONBONUSCONDITION_GARRISONED: u32 = 1 << 0;

/// `DISABLED_SUBDUED`: a microwave tank's cooking stops a garrison firing.
const DISABLED_SUBDUED: u32 = 1 << 10;

/// `OBJECT_STATUS_UNSELECTABLE`, `OBJECT_STATUS_MASKED` and
/// `OBJECT_STATUS_STEALTHED`.
const OBJECT_STATUS_UNSELECTABLE: u128 = 1 << 4;
const OBJECT_STATUS_MASKED: u128 = 1 << 22;
const OBJECT_STATUS_STEALTHED: u128 = 1 << 16;

/// `LOGICFRAMES_PER_SECOND`.
const LOGICFRAMES_PER_SECOND: u32 = 30;

/// `SECONDS_PER_LOGICFRAME_REAL`.
const SECONDS_PER_LOGICFRAME_REAL: f32 = 1.0 / 30.0;

/// A `TransportContain`'s state, with its `OpenContain` part, and an
/// `OverlordContain`'s redirection.
#[derive(Debug, Clone, PartialEq)]
pub struct TransportContain {
    /// `m_containList`: object indices, in order.
    pub contained: Vec<usize>,
    pub stealth_units_contained: i32,
    /// `m_playerEnteredMask`: the last rider's controlling player's bit.
    pub player_entered_mask: u32,
    pub load_sounds_enabled: bool,
    pub extra_slots_in_use: i32,
    pub redirection_activated: bool,
    /// `HelixContain`'s `m_portableStructureID`: the portable structure
    /// riding on the Helix, if it carries one. Every other container
    /// leaves it unset.
    pub portable_structure_id: Option<ObjectId>,
    pub payload_created: bool,
    /// `m_conditionState`: the drawable's condition at the last check.
    pub condition_state: u128,
    /// `TransportContain`'s `m_frameExitNotBusy`. A bike's `isExitBusy` is
    /// always false, so its copy is free to hold `m_scuttledOnFrame`.
    pub frame_exit_not_busy: u32,
    /// `RiderChangeContain::m_containing`: a bike is taking on a rider, so
    /// the one it replaces leaves without scuttling it.
    pub containing: bool,
    /// `m_doorCloseCountdown` and `m_whichExitPath`.
    pub door_close_countdown: u32,
    pub which_exit_path: i32,
    /// `OpenContain::setPassengerAllowedToFire(TRUE)` has run (a
    /// `PassengersFireUpgrade`): `m_passengerAllowedToFire`, copied from
    /// the template's `PassengersAllowedToFire` at construction, is now
    /// true whatever the template says.
    pub passengers_allowed_to_fire_set: bool,
}

impl Default for TransportContain {
    fn default() -> Self {
        Self {
            contained: Vec::new(),
            stealth_units_contained: 0,
            player_entered_mask: 0,
            load_sounds_enabled: true,
            extra_slots_in_use: 0,
            redirection_activated: false,
            portable_structure_id: None,
            payload_created: false,
            condition_state: 0,
            door_close_countdown: 0,
            which_exit_path: 1,
            frame_exit_not_busy: 0,
            containing: false,
            passengers_allowed_to_fire_set: false,
        }
    }
}

/// `EVAC_TO_LEFT`, `EVAC_TO_RIGHT` and `EVAC_BURST_FROM_CENTER`, as the
/// script action passes them.
pub const EVAC_TO_LEFT: i32 = 1;
pub const EVAC_TO_RIGHT: i32 = 2;
pub const EVAC_BURST_FROM_CENTER: i32 = 3;

/// `GarrisonContain`: its `OpenContain` state, of which a transport's own
/// fields go unused, and `m_originalTeam`.
#[derive(Debug, Clone, PartialEq)]
pub struct GarrisonState {
    pub contain: TransportContain,
    pub door_close_countdown: u32,
    pub original_team: Option<usize>,
    /// `m_stationPointList` and `m_stationGarrisonPointsInitialized`, of a
    /// container whose riders stay in sight.
    pub stations: Vec<([f32; 3], crate::object::ObjectId)>,
    pub stations_loaded: bool,
    /// `OpenContain::m_conditionState`: the model condition last seen by
    /// `monitorConditionChanges`, empty to begin with.
    pub condition_state: u128,
    /// An enclosing garrison's fire points, loaded once someone is inside.
    pub points: Option<Box<GarrisonPoints>>,
    /// `m_evacDisposition`: `EVAC_BURST_FROM_CENTER` unless a script sets
    /// it. Any value other than left or right bursts from the center, as
    /// the original's else branch does.
    pub evac_disposition: i32,
    /// `m_rallyValid` and `m_exitRallyPoint`.
    pub rally_valid: bool,
    pub exit_rally_point: [f32; 3],
}

impl Default for GarrisonState {
    fn default() -> Self {
        Self {
            contain: TransportContain::default(),
            door_close_countdown: 0,
            original_team: None,
            stations: Vec::new(),
            stations_loaded: false,
            condition_state: 0,
            points: None,
            evac_disposition: EVAC_BURST_FROM_CENTER,
            rally_valid: false,
            exit_rally_point: [0.0; 3],
        }
    }
}

/// `GarrisonContain::validateRallyPoint`: a valid rally point must still
/// be free exactly where it is; otherwise one is sought in a ring between
/// the garrison's bounding circle and 1.8 times it. Each search draws its
/// random start angle. Nothing moves to the point.
pub(crate) fn validate_rally_point(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
) -> io::Result<()> {
    if garrison(list, container, module).rally_valid {
        let point = garrison(list, container, module).exit_rally_point;
        let found =
            crate::build_assistant::find_rally_position(list, ctx, point, 0.0, 0.0, container)?;
        if found.is_none() {
            garrison(list, container, module).rally_valid = false;
        }
    }
    if !garrison(list, container, module).rally_valid {
        let min = crate::minefield::bounding_circle_radius(&list.objects[container].geometry);
        let center = list.objects[container].position;
        let found = crate::build_assistant::find_rally_position(
            list,
            ctx,
            center,
            min,
            min * 1.8,
            container,
        )?;
        let state = garrison(list, container, module);
        state.rally_valid = found.is_some();
        if let Some(point) = found {
            state.exit_rally_point = point;
        }
    }
    Ok(())
}

fn garrison(list: &mut ObjectList, object: usize, module: usize) -> &mut GarrisonState {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Garrison(state) => state,
        _ => unreachable!("a GarrisonContain module"),
    }
}

/// `ContainModuleInterface::setEvacDisposition`: a garrison stores the
/// value; every other container's override does nothing.
pub fn set_evac_disposition(list: &mut ObjectList, object: usize, disposition: i32) {
    if let Some(module) = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Garrison(_)))
    {
        garrison(list, object, module).evac_disposition = disposition;
    }
}

fn overlord(list: &mut ObjectList, object: usize, module: usize) -> &mut TransportContain {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Overlord(contain) | ModuleState::Transport(contain) => contain,
        _ => unreachable!("a TransportContain module"),
    }
}

/// `OpenContain`'s contained list for any of its module kinds, including a
/// garrison's own state.
fn open_contain(list: &mut ObjectList, object: usize, module: usize) -> &mut TransportContain {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Overlord(contain) | ModuleState::Transport(contain) => contain,
        ModuleState::Garrison(state) => &mut state.contain,
        _ => unreachable!("a contain module"),
    }
}

/// `HelixContain::getPortableStructure`: the object named by
/// `m_portableStructureID`, if it still exists.
pub(crate) fn helix_portable_structure(list: &ObjectList, helix: usize) -> Option<usize> {
    let id = list.objects[helix]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Transport(contain) => contain.portable_structure_id,
            _ => None,
        })?;
    list.find(id)
}

/// The `HelixContain` module of the object, if it has one.
fn helix_module(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Option<usize> {
    (0..list.objects[object].modules.len()).find(|&module| {
        matches!(
            module_data(list, ctx, object, module),
            Some(ModuleData::HelixContain(_))
        )
    })
}

/// `HelixContain`'s `m_portableStructureID` held by the module.
fn helix_portable_id(list: &ObjectList, container: usize, module: usize) -> Option<ObjectId> {
    match &list.objects[container].modules[module].state {
        ModuleState::Transport(contain) => contain.portable_structure_id,
        _ => None,
    }
}

fn set_helix_portable_id(
    list: &mut ObjectList,
    container: usize,
    module: usize,
    id: Option<ObjectId>,
) {
    match &mut list.objects[container].modules[module].state {
        ModuleState::Transport(contain) => contain.portable_structure_id = id,
        _ => unreachable!("a helix contain module"),
    }
}

/// `Object::getRelationship` of one object to another: an undetected
/// defector treats everyone as neutral, and everyone treats it as an ally,
/// before any team or player override. Otherwise the controlling player's
/// relationship to the other's player, neutral when it has none. The
/// teams' own overrides come only from scripts.
pub fn relationship(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    from: usize,
    to: usize,
) -> Relationship {
    // `getIsUndetectedDefector` is checked on us first, then on them, and
    // neither consults the teams.
    if crate::capture::is_undetected_defector(list, from) {
        return Relationship::Neutral;
    }
    if crate::capture::is_undetected_defector(list, to) {
        return Relationship::Allies;
    }
    let (from_team, to_team) = (list.objects[from].team, list.objects[to].team);
    let (from, to) = (
        controlling_player(list, ctx, from),
        controlling_player(list, ctx, to),
    );
    // Team::getRelationship and Player::getRelationship: overrides of the
    // team toward that team and its player, then of its player toward that
    // team, before its player's view of that player.
    let team = &ctx.teams.teams[from_team];
    let player = &ctx.players.players[from];
    if let Some(&relation) = team
        .team_relations
        .get(&to_team)
        .or_else(|| team.player_relations.get(&to))
        .or_else(|| player.team_relations.get(&to_team))
    {
        return relation;
    }
    ctx.players.players[from]
        .relations
        .get(&to)
        .copied()
        .unwrap_or(Relationship::Neutral)
}

/// The module data of the object's contain module, which only containers
/// built on `TransportContain` fill yet.
pub(crate) fn contain_module_data<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
) -> Option<&'a ModuleData> {
    let things = ctx.things;
    let o = &list.objects[object];
    let nuggets = &things.templates[o.template].behavior_modules;
    o.modules.iter().find_map(|m| match m.kind {
        ModuleKind::Behavior(i) if nuggets[i].is_contain() => {
            Some(&things.module_data[nuggets[i].data].data)
        }
        _ => None,
    })
}

/// The contain state whose `m_passengerAllowedToFire` an upgrade can set:
/// a transport's, an overlord's or a Helix's, and a garrison's own
/// `OpenContain` part.
fn upgradable_contain(object: &crate::object::Object) -> Option<&TransportContain> {
    object.modules.iter().find_map(|m| match &m.state {
        ModuleState::Transport(c) | ModuleState::Overlord(c) => Some(&**c),
        ModuleState::Garrison(g) => Some(&g.contain),
        _ => None,
    })
}

fn passengers_allowed_to_fire_set(list: &ObjectList, container: usize) -> bool {
    upgradable_contain(&list.objects[container]).is_some_and(|c| c.passengers_allowed_to_fire_set)
}

/// `PassengersFireUpgrade::upgradeImplementation`: the object's contain
/// module's `setPassengerAllowedToFire(TRUE)`
/// (`reference/community-OpenContain.h:163`). Containers whose state is not
/// ported keep their template's flag.
pub(crate) fn set_passenger_allowed_to_fire(list: &mut ObjectList, object: usize) {
    for m in &mut list.objects[object].modules {
        match &mut m.state {
            ModuleState::Transport(c) | ModuleState::Overlord(c) => {
                c.passengers_allowed_to_fire_set = true;
                return;
            }
            ModuleState::Garrison(g) => {
                g.contain.passengers_allowed_to_fire_set = true;
                return;
            }
            _ => {}
        }
    }
}

/// `OpenContain::isPassengerAllowedToFire` with its overrides, for a
/// passenger or, with `None`, anyone: `TransportContain` lets only
/// infantry, or asks an overlord-style container it rides on; an overlord
/// also lets portable structures and voids it when it is nested, as a
/// helix does, which lets its own portable structure and infantry. A
/// garrison always does unless subdued; the other containers ask
/// only `OpenContain`'s flag and, nested, the outer container, as do these
/// after their own tests. The flag is the template's, or true once a
/// `PassengersFireUpgrade` has set it ([`set_passenger_allowed_to_fire`]).
pub(crate) fn is_passenger_allowed_to_fire(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    passenger: Option<usize>,
) -> io::Result<bool> {
    let passenger_is = |kind: &str| {
        passenger.is_some_and(|p| is_kind_of(&ctx.things.templates[list.objects[p].template], kind))
    };
    let nested = list.objects[container].contained_by;
    let (open, transport_check, special) = match contain_module_data(list, ctx, container) {
        Some(ModuleData::TransportContain(d)) => (&d.open, true, false),
        Some(ModuleData::RiderChangeContain(d)) => (&d.transport.open, true, false),
        Some(ModuleData::InternetHackContain(d)) => (&d.transport.open, true, false),
        Some(ModuleData::OverlordContain(d)) => {
            if passenger.is_some()
                && !passenger_is("INFANTRY")
                && !passenger_is("PORTABLE_STRUCTURE")
            {
                return Ok(false);
            }
            if nested.is_some() {
                return Ok(false);
            }
            (&d.transport.open, false, true)
        }
        Some(ModuleData::HelixContain(d)) => {
            if nested.is_some() {
                return Ok(false);
            }
            // `HelixContain::isPassengerAllowedToFire`: the portable
            // structure it carries may always fire as itself.
            if passenger.is_some() && passenger == helix_portable_structure(list, container) {
                return Ok(true);
            }
            if !passenger_is("INFANTRY") {
                return Ok(false);
            }
            (&d.transport.open, false, true)
        }
        // A GarrisonContain always lets people shoot out, unless subdued.
        Some(ModuleData::GarrisonContain(_)) => {
            return Ok(list.objects[container].disabled_mask & DISABLED_SUBDUED == 0);
        }
        // The rest keep OpenContain's.
        Some(ModuleData::OpenContain(d)) => (d, false, false),
        Some(ModuleData::HealContain(d)) => (&d.open, false, false),
        Some(ModuleData::MobNexusContain(d)) => (&d.open, false, false),
        Some(ModuleData::TunnelContain(d)) => (&d.open, false, false),
        Some(ModuleData::ParachuteContain(d)) => (&d.open, false, false),
        Some(ModuleData::CaveContain(d)) => (&d.open, false, false),
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "whether this container lets its passengers fire is not ported",
            ))
        }
    };
    if transport_check && passenger.is_some() && !passenger_is("INFANTRY") {
        return Ok(false);
    }
    if let (true, false, Some(outer)) = (transport_check, special, nested) {
        if matches!(
            contain_module_data(list, ctx, outer),
            Some(ModuleData::OverlordContain(_) | ModuleData::HelixContain(_))
        ) {
            return is_passenger_allowed_to_fire(list, ctx, outer, passenger);
        }
    }
    if !open.passengers_allowed_to_fire && !passengers_allowed_to_fire_set(list, container) {
        return Ok(false);
    }
    match nested {
        Some(outer) => is_passenger_allowed_to_fire(list, ctx, outer, None),
        None => Ok(true),
    }
}

/// `isWeaponBonusPassedToPassengers` and `getWeaponBonusPassedToPassengers`:
/// the container's bonus flags, if it passes them on.
pub(crate) fn weapon_bonus_passed_to_passengers(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> u32 {
    let open = match contain_module_data(list, ctx, container) {
        Some(ModuleData::TransportContain(d)) => Some(&d.open),
        Some(ModuleData::RiderChangeContain(d)) => Some(&d.transport.open),
        Some(ModuleData::InternetHackContain(d)) => Some(&d.transport.open),
        Some(ModuleData::OverlordContain(d)) => Some(&d.transport.open),
        Some(ModuleData::HelixContain(d)) => Some(&d.transport.open),
        _ => None,
    };
    if open.is_some_and(|open| open.weapon_bonus_passed_to_passengers) {
        list.objects[container].weapon_bonus_condition
    } else {
        0
    }
}

/// The first module whose name ends in `Contain`, as `Object::getContain`
/// names one.
pub(crate) fn contain_module_index(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<usize> {
    let o = &list.objects[object];
    let nuggets = &ctx.things.templates[o.template].behavior_modules;
    o.modules
        .iter()
        .position(|m| matches!(m.kind, ModuleKind::Behavior(i) if nuggets[i].is_contain()))
}

/// `OpenContain::m_rallyPoint` when `m_rallyPointExists`: the point
/// `setRallyPoint` stored on the contain module, which is the object's
/// exit interface when it has no update exit
/// ([`crate::parking_place::set_rally_point`]).
pub(crate) fn contain_rally_point(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> Option<[f32; 3]> {
    let module = contain_module_index(list, ctx, container)?;
    list.objects[container].modules[module].rally_point
}

/// `OpenContainModuleData`, which every container class carries (directly or
/// through a transport).
pub(crate) fn open_contain_data(data: &ModuleData) -> Option<&OpenContainModuleData> {
    match data {
        ModuleData::TransportContain(d) => Some(&d.open),
        ModuleData::InternetHackContain(d) => Some(&d.transport.open),
        ModuleData::RiderChangeContain(d) => Some(&d.transport.open),
        ModuleData::HelixContain(d) => Some(&d.transport.open),
        ModuleData::OverlordContain(d) => Some(&d.transport.open),
        ModuleData::OpenContain(d) => Some(d),
        ModuleData::GarrisonContain(d) => Some(&d.open),
        ModuleData::HealContain(d) => Some(&d.open),
        ModuleData::MobNexusContain(d) => Some(&d.open),
        ModuleData::TunnelContain(d) => Some(&d.open),
        ModuleData::ParachuteContain(d) => Some(&d.open),
        ModuleData::CaveContain(d) => Some(&d.open),
        _ => None,
    }
}

/// The transport module of what holds riders: a transport, an Internet
/// Center (built on `TransportContain` too), a helix or an overlord.
fn transport_module<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    container: usize,
) -> Option<(usize, &'a TransportContainModuleData)> {
    (0..list.objects[container].modules.len()).find_map(|module| {
        match module_data(list, ctx, container, module) {
            Some(ModuleData::TransportContain(d)) => Some((module, d)),
            Some(ModuleData::InternetHackContain(d)) => Some((module, &d.transport)),
            Some(ModuleData::HelixContain(d)) => Some((module, &d.transport)),
            Some(ModuleData::OverlordContain(d)) => Some((module, &d.transport)),
            _ => None,
        }
    })
}

/// The transport module to leave by, which a bike overrides.
fn exit_transport_module<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    container: usize,
) -> Option<(usize, &'a TransportContainModuleData)> {
    let bike = (0..list.objects[container].modules.len()).find_map(|module| {
        match module_data(list, ctx, container, module) {
            Some(ModuleData::RiderChangeContain(d)) => Some((module, &d.transport)),
            _ => None,
        }
    });
    bike.or_else(|| transport_module(list, ctx, container))
}

/// `getContainCount`: a tunnel's are its system's; a heal container's are the
/// objects naming it as their container (its list is not kept).
pub(crate) fn contain_count(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> usize {
    if has_tunnel_contain(list, ctx, object) {
        return tunnel_system(list, ctx, object).map_or(0, |t| t.contained.len());
    }
    if let Some(ModuleData::HealContain(_)) = contain_module_data(list, ctx, object) {
        return list.riders_of(object).len();
    }
    for (module, m) in list.objects[object].modules.iter().enumerate() {
        match &m.state {
            ModuleState::Transport(contain) => return contain.contained.len(),
            ModuleState::Overlord(contain) => {
                // `OverlordContain::getContainCount` forwards to the contain
                // of its first rider while redirecting.
                if let Some((rider, _)) = redirected_contain(list, ctx, object, module) {
                    return contain_count(list, ctx, rider);
                }
                return contain.contained.len();
            }
            ModuleState::Garrison(state) => return state.contain.contained.len(),
            // `ParachuteContain` counts its one rider as `OpenContain` does.
            ModuleState::ParachuteContain(p) => return usize::from(p.rider.is_some()),
            _ => {}
        }
    }
    0
}

/// `Team::evacuateTeam`: record every live member holding riders first, then
/// empty each container through its own removal path (never exposing stealth
/// riders). Collecting first keeps a removal that changes an object's team
/// from shifting the list under the walk. (`Team::deleteTeam`'s default-team
/// snapshot records dead and destroyed containers too; only the
/// `evacuateTeam` form is implemented here.)
pub(crate) fn evacuate_all(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    objects: &[usize],
) -> io::Result<()> {
    let containers: Vec<usize> = objects
        .iter()
        .copied()
        .filter(|&object| {
            let o = &list.objects[object];
            o.status & crate::object::OBJECT_STATUS_DESTROYED == 0
                && !o.effectively_dead
                && contain_count(list, ctx, object) > 0
        })
        .collect();
    for container in containers {
        empty_contain(list, ctx, container)?;
    }
    Ok(())
}

/// `removeAllContained` of whichever container a team member has: a tunnel's
/// or cave's shared system, a heal pad's `contained_by` riders, a redirected
/// overlord's rider's own container, or the plain `OpenContain` list.
fn empty_contain(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
) -> io::Result<()> {
    let overlord_module = (0..list.objects[container].modules.len()).find(|&module| {
        matches!(
            module_data(list, ctx, container, module),
            Some(ModuleData::OverlordContain(_))
        )
    });
    if let Some(module) = overlord_module {
        if has_redirected_contain(list, ctx, container, module) {
            let rider = overlord(list, container, module).contained[0];
            return empty_contain(list, ctx, rider);
        }
    }
    if has_tunnel_contain(list, ctx, container) {
        let riders = tunnel_system(list, ctx, container)
            .map(|tunnels| tunnels.contained.clone())
            .unwrap_or_default();
        for rider in riders {
            remove_from_contain(list, ctx, container, rider)?;
        }
        return Ok(());
    }
    if matches!(
        contain_module_data(list, ctx, container),
        Some(ModuleData::HealContain(_))
    ) {
        for rider in heal_riders(list, container) {
            remove_from_contain(list, ctx, container, rider)?;
        }
        return Ok(());
    }
    crate::capture::remove_all_contained(list, ctx, container, false)
}

/// `getPlayerWhoEntered`.
pub(crate) fn player_entered_mask(list: &ObjectList, object: usize) -> u32 {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
                Some(contain.player_entered_mask)
            }
            ModuleState::Garrison(state) => Some(state.contain.player_entered_mask),
            _ => None,
        })
        .unwrap_or(0)
}

/// `Object::getContain` is not null.
pub(crate) fn has_contain(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let o = &list.objects[object];
    let nuggets = &ctx.things.templates[o.template].behavior_modules;
    o.modules.iter().any(|m| match m.kind {
        ModuleKind::Behavior(i) => nuggets[i].is_contain(),
        _ => false,
    })
}
