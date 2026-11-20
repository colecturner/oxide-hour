// Based on EA's OverlordContain.cpp, TransportContain.cpp, OpenContain.cpp,
// TunnelContain.cpp, Object.cpp and Thing.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Containers, so far their initial payloads: the objects an
//! `OverlordContain`'s `onObjectCreated` makes and puts inside, while the
//! container itself is still being made, and those a `TransportContain`
//! makes at its first update; and a tunnel's exit, which its spawns
//! leave by.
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

/// Which of the containers built on `TransportContain` a module is.
#[derive(Clone, Copy)]
pub(crate) enum Kind<'a> {
    Transport,
    Overlord(&'a OverlordContainModuleData),
    /// A combat bike.
    RiderChange(&'a RiderChangeContainModuleData),
    InternetHack,
    Helix,
}

/// `OverlordContain::createPayload`, from `onObjectCreated`: each payload
/// template that exists is made on the container's team and put inside
/// if the container can take it, with its load sounds off. A payload the
/// container cannot take stays where it was made.
pub(crate) fn create_payload(
    list: &mut ObjectList,
    container: usize,
    module: usize,
    data: &OverlordContainModuleData,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    overlord(list, container, module).load_sounds_enabled = false;
    for name in &data.payload_template_names {
        let Some(template) = ctx.things.find_index(name) else {
            continue;
        };
        let team = list.objects[container].team;
        let payload = new_object(list, ctx, template, Some(team), 0)?;
        let kind = Kind::Overlord(data);
        if is_valid_container_for(
            list,
            container,
            module,
            payload,
            &data.transport,
            kind,
            ctx,
            true,
        ) {
            add_to_contain(list, container, module, payload, &data.transport, kind, ctx)?;
        }
    }
    let contain = overlord(list, container, module);
    contain.load_sounds_enabled = true;
    contain.payload_created = true;
    Ok(())
}

/// `isValidContainerFor` with the capacity checked, while an overlord is
/// not redirecting (it holds nothing yet): `TransportContain`'s, then
/// `OpenContain`'s. A bike (`RiderChangeContain`'s) ignores its capacity,
/// as its new rider would put out the old, and takes only its riders
/// (and those like them); it is not being scuttled, which only a rider
/// leaving starts. The rider must be of an allowed kind and none
/// forbidden, of a relationship the container lets in, of the same
/// controlling player, transportable, and fit in the free slots. A chute,
/// a special zero-slot container, stands for its rider.
#[allow(clippy::too_many_arguments)]
fn is_valid_container_for(
    list: &ObjectList,
    container: usize,
    module: usize,
    rider: usize,
    data: &TransportContainModuleData,
    kind: Kind<'_>,
    ctx: &NewObjectContext<'_>,
    check_capacity: bool,
) -> bool {
    // `HelixContain::isValidContainerFor`: a portable structure is valid as
    // the Helix's rider while it carries none, before the transport's
    // kinds, player and slots are asked.
    if matches!(
        module_data(list, ctx, container, module),
        Some(ModuleData::HelixContain(_))
    ) && kind_of!(
        &ctx.things.templates[list.objects[rider].template],
        "PORTABLE_STRUCTURE"
    ) && helix_portable_id(list, container, module).is_none()
    {
        return true;
    }
    // A "fake" container is judged by what is inside it: a paratrooper, not
    // his chute.
    let rider = crate::parachute::rider_of(list, rider).unwrap_or(rider);
    let rider_template = list.objects[rider].template;
    if !crate::parachute::open_is_valid(list, ctx, container, rider, &data.open) {
        return false;
    }
    if controlling_player(list, ctx, rider) != controlling_player(list, ctx, container) {
        return false;
    }
    let slots = get_transport_slot_count(list, ctx, rider);
    if slots == 0 {
        return false;
    }
    if let Kind::RiderChange(d) = kind {
        // "Scuttled... too late!" (`RiderChangeContain::isValidContainerFor`):
        // once a rider has left, `m_scuttledOnFrame` (the bike's copy of
        // the exit-busy frame) turns every new rider away.
        if let ModuleState::Overlord(contain) | ModuleState::Transport(contain) =
            &list.objects[container].modules[module].state
        {
            if contain.frame_exit_not_busy != 0 {
                return false;
            }
        }
        return rider_info(ctx, d, rider_template).is_some();
    }
    if !check_capacity {
        return true;
    }
    let (ModuleState::Overlord(contain) | ModuleState::Transport(contain)) =
        &list.objects[container].modules[module].state
    else {
        return false;
    };
    contain.extra_slots_in_use + contain.contained.len() as i32 + slots <= data.slot_capacity
}

/// `RiderChangeContain`'s first rider entry whose template exists and is
/// like the rider's (`ThingTemplate::isEquivalentTo`).
fn rider_info<'d>(
    ctx: &NewObjectContext<'_>,
    data: &'d RiderChangeContainModuleData,
    template: usize,
) -> Option<&'d RiderInfo> {
    data.riders.iter().find(|info| {
        ctx.things
            .find_index(&info.template_name)
            .is_some_and(|t| is_equivalent_to(ctx, t, template))
    })
}

/// `ThingTemplate::isEquivalentTo`: the same template or final override
/// (a map.ini override and what it overrides), one reskinned from the
/// other or both from the same, or one a build variation of the other.
pub(crate) fn is_equivalent_to(ctx: &NewObjectContext<'_>, a: usize, b: usize) -> bool {
    if a == b {
        return true;
    }
    let things = ctx.things;
    // One template and a map.ini override of it share their final
    // override: a command button made before the map's overrides still
    // builds the overridden template.
    if things.resolve(a) == things.resolve(b) {
        return true;
    }
    let (ta, tb) = (&things.templates[a], &things.templates[b]);
    let from = |t: &iron_dunes_data::thing::ThingTemplate| {
        t.reskinned_from
            .as_deref()
            .and_then(|n| things.find_index(n))
    };
    let (fa, fb) = (from(ta), from(tb));
    if fa == Some(b) || fb == Some(a) || (fa.is_some() && fa == fb) {
        return true;
    }
    ta.build_variations
        .iter()
        .any(|v| v.eq_ignore_ascii_case(&tb.name))
        || tb
            .build_variations
            .iter()
            .any(|v| v.eq_ignore_ascii_case(&ta.name))
}

/// `isEnclosingContainerFor` of whatever contains the rider: a garrison as
/// its data says, never a parachute; an overlord's first rider and a
/// helix's portable structure ride on top; the rest enclose all.
pub(crate) fn encloses(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> bool {
    if list.objects[container].modules.iter().any(|m| {
        matches!(&m.state, ModuleState::Transport(contain)
            if contain.portable_structure_id == Some(list.objects[rider].id))
    }) {
        return false;
    }
    match contain_module_data(list, ctx, container) {
        Some(ModuleData::GarrisonContain(d)) => d.is_enclosing_container,
        Some(ModuleData::ParachuteContain(_)) => false,
        Some(ModuleData::OverlordContain(_)) => {
            let first = list.objects[container]
                .modules
                .iter()
                .find_map(|m| match &m.state {
                    ModuleState::Overlord(contain) => contain.contained.first().copied(),
                    _ => None,
                });
            first != Some(rider)
        }
        _ => true,
    }
}

/// `isEnclosingContainerFor`: an overlord's first rider and a helix's
/// portable structure ride on top, a transport encloses all.
fn is_enclosing_container_for(
    list: &ObjectList,
    container: usize,
    module: usize,
    rider: usize,
) -> bool {
    match &list.objects[container].modules[module].state {
        ModuleState::Overlord(contain) => contain.contained.first() != Some(&rider),
        ModuleState::Transport(contain) => {
            contain.portable_structure_id != Some(list.objects[rider].id)
        }
        // `ParachuteContain::isEnclosingContainerFor`.
        ModuleState::ParachuteContain(_) => false,
        _ => true,
    }
}

/// `ContainModuleInterface::isGarrisonable` and `getContainMax` for a
/// client: the object's `GarrisonContain` capacity, `None` when its contain
/// is not a garrison. A client query; the logic never calls it.
pub fn garrison_contain_max(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<i32> {
    match contain_module_data(list, ctx, object)? {
        ModuleData::GarrisonContain(d) => Some(d.open.contain_max),
        _ => None,
    }
}

/// `ContainModuleInterface::getContainMax` for a client (how many exit
/// slots a transport's bar shows), 0 without a contain and `None` for a
/// kind of contain not named yet. A client query; the logic never calls
/// it.
pub fn client_contain_max(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<i32> {
    get_contain_max(list, ctx, object).ok()
}

/// A garrison's riders in its `m_containList` order (what
/// `iterateContained` walks), for a client; `None` when the object's
/// contain is not a garrison.
pub fn garrison_riders(list: &ObjectList, object: usize) -> Option<Vec<usize>> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Garrison(state) => Some(state.contain.contained.clone()),
            _ => None,
        })
}

/// Whether `object` rides in a container that encloses it: hidden and out
/// of the world (`OpenContain::addOrRemoveObjFromWorld`), which a client
/// takes as `Drawable::updateHiddenStatus` deselecting it. A client
/// query; the logic never calls it.
pub fn is_enclosed_rider(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let Some(container) = list.objects[object].contained_by else {
        return false;
    };
    match contain_module_index(list, ctx, container) {
        Some(module) => is_enclosing_container_for(list, container, module, object),
        None => true,
    }
}

/// `getContainedItemsList` of the container's module, as the world
/// removal walks it. An activated overlord redirects to its first rider's
/// contain when that rider has one, as the original does. A tunnel keeps
/// its riders on the shared tracker, not in a module list.
fn contained_for_world(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> Vec<usize> {
    for module in &list.objects[container].modules {
        match &module.state {
            ModuleState::Transport(contain) => return contain.contained.clone(),
            ModuleState::Overlord(contain) => {
                if contain.redirection_activated {
                    if let Some(&first) = contain.contained.first() {
                        if contain_module_data(list, ctx, first).is_some() {
                            return contained_for_world(list, ctx, first);
                        }
                    }
                }
                return contain.contained.clone();
            }
            ModuleState::Garrison(state) => return state.contain.contained.clone(),
            ModuleState::ParachuteContain(parachute) => {
                return parachute.rider.into_iter().collect()
            }
            _ => {}
        }
    }
    Vec::new()
}

/// `OpenContain::addOrRemoveObjFromWorld`, removing: the rider leaves the
/// partition and the pathfinder's map (`removeUnitFromPathfindMap`: a
/// unit's position and goal; the original only warns about a structure, a
/// wall walker or a fence). Then every contained object its container
/// does not enclose, such as the rider of a parachute, leaves too. The
/// rider first leaves its AI group, which is destroyed if it was the last
/// member (`OpenContain.cpp:253-254`). This port keeps no ghost objects, so
/// a structure leaves the partition like anything else.
fn remove_obj_from_world(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    rider: usize,
) -> io::Result<()> {
    let thing = &ctx.things.templates[list.objects[rider].template];
    let contained = contained_for_world(list, ctx, rider);
    list.leave_ai_group(rider);
    unregister_object(list, rider);
    if !kind_of!(thing, "MINE")
        && !kind_of!(thing, "PROJECTILE")
        && !kind_of!(thing, "BRIDGE_TOWER")
        && !kind_of!(thing, "BLAST_CRATER")
    {
        remove_unit_from_pathfind_map(list, ctx, rider)?;
    }
    for item in contained {
        if !encloses(list, ctx, rider, item) {
            remove_obj_from_world(list, ctx, item)?;
        }
    }
    Ok(())
}

/// `OpenContain::addOrRemoveObjFromWorld`, adding: the rider returns to
/// the partition and the pathfinder's map, then every contained object
/// its container does not enclose, such as the rider of a parachute,
/// comes back with it. A new rider is in no group.
fn add_obj_to_world(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    rider: usize,
) -> io::Result<()> {
    let contained = contained_for_world(list, ctx, rider);
    register_object(list, rider);
    add_object_to_pathfind_map(list, ctx, rider);
    for item in contained {
        if !encloses(list, ctx, rider, item) {
            add_obj_to_world(list, ctx, item)?;
        }
    }
    Ok(())
}

/// `Object::getTransportSlotCount`: a chute counts as what it holds.
pub(crate) fn get_transport_slot_count(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> i32 {
    let o = &list.objects[object];
    if o.modules
        .iter()
        .any(|m| matches!(m.state, ModuleState::ParachuteContain(_)))
    {
        return crate::parachute::rider_of(list, object)
            .map_or(0, |rider| get_transport_slot_count(list, ctx, rider));
    }
    i32::from(ctx.things.templates[o.template].transport_slot_count)
}

/// `Weapon::transferNextShotStatsFrom`: refresh the source's status for
/// the current frame (`Weapon::getStatus`, which the original calls), then
/// copy its next shot and reload frames and that status to the other
/// weapon. The source keeps the refreshed status, as in the original.
fn transfer_next_shot_stats(
    from: &mut crate::weapon::Weapon,
    to: &mut crate::weapon::Weapon,
    frame: u32,
) {
    let status = from.get_status(frame);
    to.when_we_can_fire_again = from.when_we_can_fire_again;
    to.when_last_reload_started = from.when_last_reload_started;
    to.status = status;
}

/// `TransportContain::onContaining` and `onRemoving`, the post-ship
/// Jarmen Kell fix: a combat bike and the hero salvager it carries swap
/// their secondary weapon's next-shot time, reload start and status.
/// `to_bike` picks the direction (the rider's to the bike as it enters,
/// the bike's to the rider as it leaves).
fn transfer_combat_bike_weapon_timer(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    bike: usize,
    rider: usize,
    to_bike: bool,
) {
    let bike_thing = &ctx.things.templates[list.objects[bike].template];
    let rider_thing = &ctx.things.templates[list.objects[rider].template];
    if !kind_of!(bike_thing, "CLIFF_JUMPER")
        || !kind_of!(rider_thing, "HERO")
        || !kind_of!(rider_thing, "SALVAGER")
    {
        return;
    }
    crate::ai::attack::update_weapon_set(list, ctx, bike);
    crate::ai::attack::update_weapon_set(list, ctx, rider);
    // `SECONDARY_WEAPON`.
    const SECONDARY_WEAPON: usize = 1;
    let (source_index, target_index) = if to_bike {
        (rider, bike)
    } else {
        (bike, rider)
    };
    if source_index == target_index {
        return;
    }
    let (source_object, target_object) = list.objects.pair_mut(source_index, target_index);
    let (source_slot, target_slot) = (
        source_object.weapon_set.weapons[SECONDARY_WEAPON].as_mut(),
        target_object.weapon_set.weapons[SECONDARY_WEAPON].as_mut(),
    );
    let (Some(source), Some(target)) = (source_slot, target_slot) else {
        return;
    };
    transfer_next_shot_stats(source, target, ctx.frame);
}

/// `OpenContain::onContaining`'s audio: the container's `SoundEnter`
/// following it, unless its load sounds are off.
fn open_contain_on_containing(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    load_sounds_enabled: bool,
) {
    if load_sounds_enabled {
        let id = list.objects[container].id;
        let thing = &ctx.things.templates[list.objects[container].template];
        list.fx_events.object_sound(thing, "SoundEnter", id);
    }
}

/// `OpenContain::onRemoving`: the container's `SoundExit` following it,
/// then the rider's `SoundFallingFromPlane` following the rider.
fn open_contain_on_removing(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
) {
    let id = list.objects[container].id;
    let thing = &ctx.things.templates[list.objects[container].template];
    list.fx_events.object_sound(thing, "SoundExit", id);
    let id = list.objects[rider].id;
    let thing = &ctx.things.templates[list.objects[rider].template];
    list.fx_events
        .object_sound(thing, "SoundFallingFromPlane", id);
}

/// `m_loadSoundsEnabled` of a transport's or garrison's contain state.
fn load_sounds_enabled(list: &ObjectList, container: usize, module: usize) -> bool {
    match &list.objects[container].modules[module].state {
        ModuleState::Transport(c) | ModuleState::Overlord(c) => c.load_sounds_enabled,
        ModuleState::Garrison(g) => g.contain.load_sounds_enabled,
        _ => true,
    }
}

/// `OpenContain::doLoadSound` (`load` true) or `doUnloadSound`: the
/// container module's `EnterSound` / `ExitSound` following the
/// container, once a frame; loading only while its load sounds are on.
fn open_contain_load_sound(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    load: bool,
    load_sounds_enabled: bool,
) {
    if load && !load_sounds_enabled {
        return;
    }
    let Some(data) = module_data(list, ctx, container, module).and_then(open_contain_data) else {
        return;
    };
    let event = if load {
        &data.enter_sound
    } else {
        &data.exit_sound
    };
    let id = list.objects[container].id;
    list.fx_events.object_sound_once_a_frame(event, id);
}

/// `OpenContain::addToContain`, while an overlord is not redirecting:
/// the rider joins the list, leaves the world if the container encloses
/// it, the riders are redeployed, then `onContaining` and the rider's
/// `onContainedBy`. `HelixContain::addToContain` instead designates a
/// portable structure when the Helix carries none: it rides on top, off
/// the list, with the Helix as its container, and nothing else happens; a
/// second portable structure falls back to the transport's list. The drawable's `LOADED` follows the
/// list; the load sounds are off.
pub(crate) fn add_to_contain(
    list: &mut ObjectList,
    container: usize,
    module: usize,
    rider: usize,
    data: &TransportContainModuleData,
    kind: Kind<'_>,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let helix = matches!(
        module_data(list, ctx, container, module),
        Some(ModuleData::HelixContain(_))
    );
    if helix
        && kind_of!(
            &ctx.things.templates[list.objects[rider].template],
            "PORTABLE_STRUCTURE"
        )
        && helix_portable_id(list, container, module).is_none()
    {
        // `HelixContain::addToContain` takes its first portable structure
        // itself: it fools the structure into thinking the Helix is its
        // container, and nothing else. The structure joins no list and
        // `onContaining` never runs, so it is not held or garrisoned.
        set_helix_portable_id(list, container, module, Some(list.objects[rider].id));
        list.set_contained_by(rider, Some(container));
        return Ok(());
    }
    if crate::sticky_bomb::stopped_by_booby_trap(list, ctx, container, rider)? {
        return Ok(());
    }
    if list.objects[rider].contained_by.is_some() {
        return Ok(());
    }
    let thing = &ctx.things.templates[list.objects[rider].template];
    let player = controlling_player(list, ctx, rider);
    let contain = overlord(list, container, module);
    contain.contained.push(rider);
    if kind_of!(thing, "STEALTH_GARRISON") {
        contain.stealth_units_contained += 1;
    }
    overlord(list, container, module).player_entered_mask = 1 << player;
    let enclosing = is_enclosing_container_for(list, container, module, rider);
    if enclosing {
        remove_obj_from_world(list, ctx, rider)?;
    }
    redeploy_occupants(list, ctx, container)?;
    if let Kind::RiderChange(d) = kind {
        rider_change_on_containing(list, ctx, container, module, rider, d)?;
    }

    // TransportContain::onContaining: `OpenContain::onContaining` first,
    // then riders are held, take their extra slots, and may arm the
    // container.
    let load_sounds = overlord(list, container, module).load_sounds_enabled;
    open_contain_on_containing(list, ctx, container, load_sounds);
    set_disabled(list, rider, DISABLED_HELD, ctx);
    let slots = get_transport_slot_count(list, ctx, rider);
    overlord(list, container, module).extra_slots_in_use += slots - 1;
    if data.armed_riders_upgrade_weapon_set {
        let_riders_upgrade_weapon_set(list, ctx, container, module);
    }
    transfer_combat_bike_weapon_timer(list, ctx, container, rider, true);
    // InternetHackContain::onContaining: every rider with an AI is told to
    // hack at once. `privateHackInternet` clears the machine and sets the
    // command source before its `findUpdateModule` fails, so a rider
    // without a `HackInternetAIUpdate` is left idle rather than skipped
    // here (`ai_hack_internet` handles the missing data).
    if let Kind::InternetHack = kind {
        if let Some(ai) = list.objects[rider]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        {
            crate::ai::hack::ai_hack_internet(list, ctx, rider, ai, CommandSource::Ai)?;
        }
    }
    // OverlordContain::onContaining: a portable structure turns on the
    // redirection, and gives the container its experience. Stealth would
    // be granted to it by a stealthed container, which none is yet.
    if let Kind::Overlord(overlord_data) = kind {
        if kind_of!(thing, "PORTABLE_STRUCTURE") {
            overlord(list, container, module).redirection_activated = true;
            if overlord_data.experience_sink_for_rider {
                list.objects[rider].experience_sink = list.objects[container].id;
            }
            debug_assert_eq!(list.objects[container].status & OBJECT_STATUS_STEALTHED, 0);
        }
    }

    // HelixContain::onContaining: the garrisoned version of its weapon.
    if helix {
        crate::weapon::set_weapon_bonus_condition(
            list,
            ctx,
            rider,
            WEAPONBONUSCONDITION_GARRISONED,
            true,
        )?;
    }

    on_contained_by(list, ctx, container, rider, enclosing);
    // `doLoadSound`, after `onContainedBy`.
    let load_sounds = load_sounds_enabled(list, container, module);
    open_contain_load_sound(list, ctx, container, module, true, load_sounds);
    Ok(())
}

/// `Object::onContainedBy`: unselectable, and masked if enclosed; then
/// its look and value are made again (no longer looking).
fn on_contained_by(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
    enclosing: bool,
) {
    let frame = ctx.frame;
    list.set_contained_by(rider, Some(container));
    let object = &mut list.objects[rider];
    object.status |= OBJECT_STATUS_UNSELECTABLE;
    if enclosing {
        object.status |= OBJECT_STATUS_MASKED;
    } else {
        object.status &= !OBJECT_STATUS_MASKED;
    }
    object.contained_by_frame = frame;
    handle_partition_cell_maintenance(list, ctx, rider);
}

/// `Object::onRemovedFrom`.
fn on_removed_from(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, rider: usize) {
    let o = &mut list.objects[rider];
    o.status &= !(OBJECT_STATUS_MASKED | OBJECT_STATUS_UNSELECTABLE);
    o.contained_by = None;
    o.contained_by_frame = 0;
    handle_partition_cell_maintenance(list, ctx, rider);
}

/// `RiderChangeContain::onContaining`, before the transport's: for its
/// rider entry (none if the rider is like none), the bike takes the
/// entry's weapon set flag, status and locomotor set (the current
/// locomotor chosen for where it is), and the rider's veterancy level,
/// whose experience is then 0. The entry's model condition is the one
/// its weapon set flag implies (another is an error), and its command
/// set is the control bar's. A bike that already made its payload first
/// evacuates the rider it replaces, instantly and exposing stealth
/// garrison riders, then marks itself detected if it is stealthed.
fn rider_change_on_containing(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    bike: usize,
    module: usize,
    rider: usize,
    data: &RiderChangeContainModuleData,
) -> io::Result<()> {
    let unsupported = |m: &str| io::Error::new(io::ErrorKind::Unsupported, m.to_owned());
    if overlord(list, bike, module).payload_created {
        // `m_containing`: the rider this one replaces leaves without
        // scuttling the bike. The original keeps it set through the
        // transport's `onContaining` too, which never reads it.
        // `AIUpdateInterface::aiEvacuateInstantly(TRUE, CMD_FROM_AI)`
        // through `aiDoCommand`: a bike that may not respond (asleep under
        // a computer player) or is subdued stays shut; otherwise
        // stealth-garrison riders are exposed and every rider is ordered
        // out at once. The new rider is already on the list but not yet
        // contained by the bike, so its `removeFromContain` does nothing
        // (see `exit_object_via_door`).
        let Some(ai) = crate::pathfind::ai_module(list, bike) else {
            return Err(unsupported(
                "a bike without an AI replacing its rider is not ported",
            ));
        };
        if crate::ai::combat_drop::allowed_to_respond_to_ai_commands(
            list,
            ctx,
            bike,
            ai,
            CommandSource::Ai,
        ) && list.objects[bike].disabled_mask & DISABLED_SUBDUED == 0
        {
            overlord(list, bike, module).containing = true;
            let evacuated = (|| {
                let riders = overlord(list, bike, module).contained.clone();
                for rider in riders {
                    if kind_of!(
                        &ctx.things.templates[list.objects[rider].template],
                        "STEALTH_GARRISON"
                    ) {
                        crate::stealth::mark_as_detected_by_ability(list, ctx, rider)?;
                    }
                }
                order_all_passengers_to_exit(list, ctx, bike, true)
            })();
            overlord(list, bike, module).containing = false;
            evacuated?;
        }
    }
    let Some(info) = rider_info(ctx, data, list.objects[rider].template) else {
        return Ok(());
    };
    let weapon_set = WEAPON_SET_NAMES[info.weapon_set_flag];
    if weapon_set.strip_prefix("WEAPON_") != Some(MODEL_CONDITION_NAMES[info.model_condition]) {
        return Err(unsupported(
            "a bike's rider condition other than its weapon set's is not ported",
        ));
    }
    let o = &mut list.objects[bike];
    o.weapon_set_flags |= 1 << info.weapon_set_flag;
    o.status |= 1 << info.object_status;
    // `Object::setWeaponSetFlag` updates the weapon set at once.
    crate::ai::attack::update_weapon_set(list, ctx, bike);
    if let Some(ai) = crate::pathfind::ai_module(list, bike) {
        let Some(ai_data) = module_data(list, ctx, bike, ai).and_then(ModuleData::ai_update) else {
            return Err(unsupported("a bike's special AI is not ported"));
        };
        let [x, y, _] = list.objects[bike].position;
        let surfaces = list
            .pathfinder
            .valid_surfaces_at(list.objects[bike].layer, x, y);
        let ModuleState::Ai(state) = &mut list.objects[bike].modules[ai].state else {
            unreachable!("an AI module");
        };
        let changed = state.choose_locomotor_set_noting_change(
            ai_data,
            info.locomotor_set,
            ctx.locomotors,
            ctx.frame,
            ctx.random,
            surfaces,
        );
        if changed == Some(true) {
            list.recompute_group_speed_of(bike);
        }
    }
    if list.objects[bike].status & OBJECT_STATUS_STEALTHED != 0 {
        crate::stealth::mark_as_detected_by_ability(list, ctx, bike)?;
    }
    // `setVeterancyLevel(..., FALSE)` and `setExperienceAndLevel(0, FALSE)`:
    // no promotion feedback.
    let level = list.objects[rider].veterancy_level;
    set_veterancy_level_quietly(list, bike, level, ctx)?;
    if ctx.things.templates[list.objects[rider].template].is_trainable {
        set_veterancy_level_quietly(list, rider, 0, ctx)?;
        list.objects[rider].experience = 0;
    }
    Ok(())
}

/// `RiderChangeContain::onRemoving` once `TransportContain::onRemoving` is
/// done: the bike clears the rider entry's weapon set flag and object
/// status, gives the rider its veterancy level and goes back to zero, and
/// is scuttled when the rider is not being replaced. The model condition
/// is the client's. The scuttle frame reuses the bike's unused exit-busy
/// field, as its `isExitBusy` always answers false.
fn rider_change_on_removing(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    bike: usize,
    module: usize,
    rider: usize,
    data: &RiderChangeContainModuleData,
) -> io::Result<()> {
    if list.objects[bike].effectively_dead {
        destroy_object(list, ctx, rider)?;
        return Ok(());
    }
    if let Some(info) = rider_info(ctx, data, list.objects[rider].template) {
        let o = &mut list.objects[bike];
        o.weapon_set_flags &= !(1 << info.weapon_set_flag);
        o.status &= !(1 << info.object_status);
        // `Object::clearWeaponSetFlag` updates the weapon set at once.
        crate::ai::attack::update_weapon_set(list, ctx, bike);
        // Transfer experience from the bike to the rider; a null player is
        // game teardown in the original and is not modelled.
        let level = list.objects[bike].veterancy_level;
        set_veterancy_level_quietly(list, rider, level, ctx)?;
        if ctx.things.templates[list.objects[bike].template].is_trainable {
            set_veterancy_level_quietly(list, bike, 0, ctx)?;
            list.objects[bike].experience = 0;
        }
    }
    // Not replacing a rider: the bike is scuttled, unselectable and
    // immobile if it was not already moving. `m_containing` is true only
    // while the replacement rider is taken on.
    if !overlord(list, bike, module).containing {
        let now = ctx.frame;
        let moving = ai_module(list, bike).is_some_and(
            |m| matches!(&list.objects[bike].modules[m].state, ModuleState::Ai(ai) if ai.is_moving()),
        );
        overlord(list, bike, module).frame_exit_not_busy = now;
        let o = &mut list.objects[bike];
        o.status |= OBJECT_STATUS_UNSELECTABLE;
        if !moving {
            o.status |= status_bit!("IMMOBILE");
        }
    }
    Ok(())
}

/// `TransportContain::letRidersUpgradeWeaponSet`: the container takes
/// the `PLAYER_UPGRADE` weapon set while an infantry rider has a weapon
/// that reaches past contact and does damage. (Its loop reads the list's
/// end as a rider, taken to be none.)
fn let_riders_upgrade_weapon_set(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
) {
    let riders = overlord(list, container, module).contained.clone();
    let viable = riders.iter().any(|&rider| {
        let thing = &ctx.things.templates[list.objects[rider].template];
        if !kind_of!(thing, "INFANTRY") {
            return false;
        }
        let Some(set) = find_weapon_template_set(thing, list.objects[rider].weapon_set_flags)
        else {
            return false;
        };
        thing.weapon_sets[set]
            .weapons
            .iter()
            .flatten()
            .filter_map(|&key| ctx.weapons.get(key))
            .any(|w| !is_contact_weapon(w) && is_damage_weapon(w))
    });
    let bit = 1
        << WEAPON_SET_NAMES
            .iter()
            .position(|&n| n == "PLAYER_UPGRADE")
            .expect("a weapon set");
    let o = &mut list.objects[container];
    if viable {
        o.weapon_set_flags |= bit;
    } else {
        o.weapon_set_flags &= !bit;
    }
    // `setWeaponSetFlag` and `clearWeaponSetFlag` update the weapon set at
    // once.
    crate::ai::attack::update_weapon_set(list, ctx, container);
}

/// `WeaponTemplate::isContactWeapon` (`RATIONALIZE_ATTACK_RANGE`): its
/// range, less a quarter cell, is under a cell.
pub(crate) fn is_contact_weapon(weapon: &WeaponTemplate) -> bool {
    weapon.attack_range - PATHFIND_CELL_SIZE_F * 0.25 < PATHFIND_CELL_SIZE_F
}

/// `Weapon::isDamageWeapon`: deploying and disarming count, hacking does
/// not, and others by their damage.
pub(crate) fn is_damage_weapon(weapon: &WeaponTemplate) -> bool {
    match DAMAGE_TYPE_NAMES[weapon.damage_type] {
        "DEPLOY" | "DISARM" => true,
        "HACK" => false,
        _ => weapon.primary_damage > 0.0 || weapon.secondary_damage > 0.0,
    }
}

/// `MAX_FIRE_POINTS`.
const MAX_FIRE_POINTS: usize = 32;

/// `OpenContain::containReactToTransformChange` and `redeployOccupants`:
/// the fire points are looked up again (`getMultiLogicalBonePosition`,
/// the art's `FIREPOINT01` onward through the transform), then each
/// rider, the last in first, goes to the next one in turn
/// (`putObjAtNextFirePoint`): set to its position if the container
/// encloses it, otherwise to its whole transform. With `PassengersInTurret`
/// each rider instead goes to that `FIREPOINTnn` bone turned by the
/// turret's logic angle (`getSingleLogicalBonePositionOnTurret`). Without
/// fire points, or when the turret bone is unavailable, a rider goes to
/// the container's position.
pub(crate) fn redeploy_occupants(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> io::Result<()> {
    // GarrisonContain::redeployOccupants replaces OpenContain's.
    if let Some((module, d)) = garrison_module(list, ctx, container) {
        return redeploy_garrison(list, ctx, container, module, d);
    }
    // A HealContain keeps OpenContain's: its riders, the last in first,
    // each at the next fire point (without any, the pad's position).
    if let Some((module, d)) = heal_module(list, ctx, container) {
        let riders = heal_riders(list, container);
        if riders.is_empty() {
            return Ok(());
        }
        let in_turret = d.open.passengers_in_turret;
        return put_at_fire_points(list, ctx, container, module, &riders, in_turret);
    }
    let Some((module, data)) = (0..list.objects[container].modules.len()).find_map(|m| {
        match module_data(list, ctx, container, m) {
            Some(ModuleData::OverlordContain(d)) => Some((m, &d.transport.open)),
            Some(ModuleData::TransportContain(d)) => Some((m, &d.open)),
            Some(ModuleData::RiderChangeContain(d)) => Some((m, &d.transport.open)),
            Some(ModuleData::InternetHackContain(d)) => Some((m, &d.transport.open)),
            Some(ModuleData::HelixContain(d)) => Some((m, &d.transport.open)),
            _ => None,
        }
    }) else {
        return Ok(());
    };
    let riders = overlord(list, container, module).contained.clone();
    if riders.is_empty() {
        return Ok(());
    }
    // HelixContain::redeployOccupants: each rider, first in first, goes
    // 8 above the container's position.
    if let Some(ModuleData::HelixContain(_)) = module_data(list, ctx, container, module) {
        let mut pos = list.objects[container].position;
        pos[2] += 8.0;
        for &rider in &riders {
            set_position(list, ctx, rider, pos)?;
        }
        return Ok(());
    }
    put_at_fire_points(
        list,
        ctx,
        container,
        module,
        &riders,
        data.passengers_in_turret,
    )
}

/// `OpenContain::redeployOccupants`' walk over the riders, the last in
/// first, each through `putObjAtNextFirePoint`.
pub(crate) fn put_at_fire_points(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    riders: &[usize],
    passengers_in_turret: bool,
) -> io::Result<()> {
    // `m_firePointSize`: the number of `FIREPOINTnn` bones, which the
    // turret branch still wraps its own names by.
    let bones = pristine_bone_transforms(list, ctx, container, b"FIREPOINT", 1, MAX_FIRE_POINTS)?;
    if bones.is_empty() {
        let pos = list.objects[container].position;
        for &rider in riders.iter().rev() {
            set_position(list, ctx, rider, pos)?;
        }
        return Ok(());
    }
    if passengers_in_turret {
        let mut next = 0;
        for &rider in riders.iter().rev() {
            let name = format!("FIREPOINT{:02}", next + 1).into_bytes();
            let enclosing = is_enclosing_container_for(list, container, module, rider);
            match single_logical_bone_position_on_turret(list, ctx, container, 0, &name)? {
                Some(m) if enclosing => set_position(list, ctx, rider, m.translation())?,
                Some(m) => set_transform_matrix(list, ctx, rider, &m)?,
                None => {
                    let pos = list.objects[container].position;
                    set_position(list, ctx, rider, pos)?;
                }
            }
            next += 1;
            if next >= bones.len() {
                next = 0;
            }
        }
        return Ok(());
    }
    // `convertBonePosToWorldPos` inlines `Matrix3D::mul`'s summation order,
    // with the x87's rounding.
    let transform = object_transform(list, container);
    let fire_points: Vec<Matrix3D> = bones
        .iter()
        .map(|bone| Matrix3D::multiply_retail_x87(&transform, bone))
        .collect();
    let mut next = 0;
    for &rider in riders.iter().rev() {
        let m = fire_points[next];
        // `isEnclosingContainerFor`: an overlord's first rider and a
        // helix's portable structure take the whole transform; every
        // other container (`OpenContain`'s) encloses its riders.
        if is_enclosing_container_for(list, container, module, rider) {
            set_position(list, ctx, rider, m.translation())?;
        } else {
            set_transform_matrix(list, ctx, rider, &m)?;
        }
        next += 1;
        if next >= fire_points.len() {
            next = 0;
        }
    }
    Ok(())
}

/// `TransportContain::createPayload`: the payload's template is made
/// that many times on the controlling player's default team, each put
/// inside if the transport can take it, with the load sounds off.
fn create_transport_payload(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    data: &TransportContainModuleData,
    kind: Kind<'_>,
) -> io::Result<()> {
    let payload = &data.initial_payload;
    let Some(template) = ctx.things.find_index(&payload.template_name) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a transport's initial payload names no template",
        ));
    };
    let player = controlling_player(list, ctx, container);
    let Some(team) = ctx.players.players[player].default_team else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a transport's player has no default team",
        ));
    };
    overlord(list, container, module).load_sounds_enabled = false;
    for _ in 0..payload.count {
        let rider = new_object(list, ctx, template, Some(team), 0)?;
        if is_valid_container_for(list, container, module, rider, data, kind, ctx, true) {
            add_to_contain(list, container, module, rider, data, kind, ctx)?;
        }
    }
    overlord(list, container, module).load_sounds_enabled = true;
    Ok(())
}

/// `Object::kill(DAMAGE_UNRESISTABLE, DEATH_TOPPLED)`, as a scuttled bike
/// goes: no destruction, it sinks.
fn kill_toppled(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let info = DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|n| *n == "UNRESISTABLE")
            .expect("a damage type"),
        death_type: DEATH_NAMES
            .iter()
            .position(|n| *n == "TOPPLED")
            .expect("a death type"),
        source: None,
        amount: crate::body::max_health(&list.objects[object]),
        kill: true,
        status_type: 0,
    };
    attempt_damage(list, ctx, object, &info)
}

/// `TransportContain::update`, for a transport, an overlord (whose
/// payload is already made) and the containers built on a transport. A
/// helix first moves the portable structure it carries to its own
/// position and orientation. The first update makes the initial payload;
/// an `InternetHackContain` rider starts hacking as it enters, so an
/// initial payload follows the same path. With a health regen,
/// each rider in `getContainedItemsList` (an activated overlord's first
/// rider's contain, when it has one) below its maximum health heals
/// `maxHealth * healthRegen / 100 * SECONDS_PER_LOGICFRAME_REAL` this
/// frame from the container (`attemptHealing`); riders at full health are
/// left alone. Then
/// `OpenContain::update` forgets who entered and redeploys the riders if
/// the drawable's condition changed (`monitorConditionChanges`), then its
/// door counts down, and a dead wanter leaves its enter/exit map (a
/// Chinook's). It updates every frame. A bike
/// whose rider has left is killed with `DEATH_TOPPLED` once its scuttle
/// delay passes.
pub(crate) fn update_transport(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &TransportContainModuleData,
    kind: Kind<'_>,
) -> io::Result<u32> {
    // `HelixContain::update`: the portable structure follows the Helix's
    // position and orientation before the transport's update.
    if let Kind::Helix = kind {
        if let Some(portable) = helix_portable_structure(list, object) {
            let (position, orientation) = (
                list.objects[object].position,
                list.objects[object].orientation,
            );
            set_position(list, ctx, portable, position)?;
            set_orientation(list, ctx, portable, orientation)?;
        }
    }
    if !overlord(list, object, module).payload_created {
        if data.initial_payload.count > 0 {
            create_transport_payload(list, ctx, object, module, data, kind)?;
        }
        overlord(list, object, module).payload_created = true;
    }
    if let Kind::RiderChange(d) = kind {
        let scuttled = overlord(list, object, module).frame_exit_not_busy;
        if scuttled != 0 && scuttled.wrapping_add(d.scuttle_frames) <= ctx.frame {
            overlord(list, object, module).frame_exit_not_busy = 0;
            kill_toppled(list, ctx, object)?;
        }
    }
    if data.health_regen != 0.0 {
        // `getObject()->getContain()->getContainedItemsList()`: an activated
        // overlord answers with its first rider's contain, if it has one.
        let riders = crate::ai::group::rider_list(list, ctx, object);
        for rider in riders {
            let max = crate::body::max_health(&list.objects[rider]);
            if crate::body::health(&list.objects[rider]) < max {
                // `max * regen / 100.0f * SECONDS_PER_LOGICFRAME_REAL` in the
                // source; retail multiplies by the frame time first, then by
                // the rounded reciprocal `0.01f` (0x66673e-0x66674c).
                let regen = max * data.health_regen * SECONDS_PER_LOGICFRAME_REAL * 0.01;
                crate::body::attempt_healing(list, ctx, rider, regen, Some(object))?;
            }
        }
    }
    // `OpenContain::update` forgets who entered and compares the art
    // before its door counts down (`reference/ea-OpenContain.cpp:200-218`):
    // a door an exit has just opened redeploys the riders this frame, and
    // its closing a frame later redeploys them again.
    overlord(list, object, module).player_entered_mask = 0;
    let condition = model_condition(list, ctx, object)?;
    if condition != overlord(list, object, module).condition_state {
        redeploy_occupants(list, ctx, object)?;
        overlord(list, object, module).condition_state = condition;
    }
    let contain = overlord(list, object, module);
    if contain.door_close_countdown > 0 {
        contain.door_close_countdown -= 1;
        if contain.door_close_countdown == 0 {
            let c = &mut list.objects[object].module_conditions;
            *c = (*c & !condition_bit("DOOR_1_OPENING")) | condition_bit("DOOR_1_CLOSING");
        }
    }
    // `pruneDeadWanters`. Only a Chinook's AI asks
    // `hasObjectsWantingToEnterOrExit`, so the scan is skipped elsewhere.
    let chinook = crate::pathfind::ai_module(list, object).is_some_and(|m| {
        matches!(&list.objects[object].modules[m].state, ModuleState::Ai(state) if state.chinook.is_some())
    });
    if chinook {
        crate::ai::chinook::prune_dead_wanters(list, object);
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `HelixContain::onObjectCreated` (`createPayload`): each payload
/// template that exists is made on the container's team and put inside if
/// the Helix can take it, with the load sounds off; a portable structure
/// becomes the one it carries. A payload it cannot take stays where it was
/// made. The payload counts as made either way.
pub(crate) fn create_helix_payload(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    data: &HelixContainModuleData,
) -> io::Result<()> {
    overlord(list, container, module).load_sounds_enabled = false;
    for name in &data.payload_template_names {
        let Some(template) = ctx.things.find_index(name) else {
            continue;
        };
        let team = list.objects[container].team;
        let payload = new_object(list, ctx, template, Some(team), 0)?;
        if is_valid_container_for(
            list,
            container,
            module,
            payload,
            &data.transport,
            Kind::Helix,
            ctx,
            true,
        ) {
            add_to_contain(
                list,
                container,
                module,
                payload,
                &data.transport,
                Kind::Helix,
                ctx,
            )?;
        }
    }
    let contain = overlord(list, container, module);
    contain.load_sounds_enabled = true;
    contain.payload_created = true;
    Ok(())
}

fn door_close_countdown(list: &mut ObjectList, object: usize, module: usize) -> &mut u32 {
    match &mut list.objects[object].modules[module].state {
        ModuleState::OpenContain {
            door_close_countdown,
            ..
        } => door_close_countdown,
        ModuleState::Garrison(state) => &mut state.door_close_countdown,
        ModuleState::Cave(cave) => &mut cave.door_close_countdown,
        _ => unreachable!("a GarrisonContain, HealContain, TunnelContain or CaveContain module"),
    }
}

/// `OpenContain::update`'s door: when its countdown runs out, the door
/// goes from `DOOR_1_OPENING` to `DOOR_1_CLOSING`.
pub(crate) fn update_door(list: &mut ObjectList, object: usize, module: usize) {
    let countdown = door_close_countdown(list, object, module);
    if *countdown == 0 {
        return;
    }
    *countdown -= 1;
    if *countdown == 0 {
        let c = &mut list.objects[object].module_conditions;
        *c = (*c & !condition_bit("DOOR_1_OPENING")) | condition_bit("DOOR_1_CLOSING");
    }
}

/// `Object::getSingleLogicalBonePosition`: the art's bone of that name
/// (`Drawable::getPristineBonePositions`) through the drawable's
/// transform (`Thing::convertBonePosToWorldPos`), else the object's
/// position.
pub(crate) fn single_logical_bone_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    name: &[u8],
) -> io::Result<[f32; 3]> {
    let bones = pristine_bone_transforms(list, ctx, object, name, 0, 1)?;
    match bones.first() {
        Some(bone) => {
            let transform = object_transform(list, object);
            Ok(transform.bone_pos_to_world_retail(bone.translation()))
        }
        None => Ok(list.objects[object].position),
    }
}

/// `OpenContain::onDie` for a plain `TransportContain`: its riders take
/// their share of damage, those who could not get out are killed, and
/// the rest come out.
pub(crate) fn transport_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &TransportContainModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    // `HelixContain::onDie`: the portable structure it carries dies before
    // the base `TransportContain::onDie`, which checks the die mux.
    if let Some(portable) = helix_portable_structure(list, container) {
        kill(list, ctx, portable)?;
    }
    if !is_die_applicable(list, container, &d.open.die_mux, info) {
        return Ok(());
    }
    if d.open.damage_percentage_to_units > 0.0 {
        process_damage_to_contained(list, ctx, container, module, d)?;
    }
    // TransportContain::killRidersWhoAreNotFreeToExit.
    for rider in overlord(list, container, module).contained.clone() {
        if list.objects[rider].contained_by != Some(container)
            || is_specific_rider_free_to_exit(list, ctx, container, rider)?
        {
            continue;
        }
        if d.destroy_riders_who_are_not_free_to_exit {
            destroy_object(list, ctx, rider)?;
        } else {
            kill(list, ctx, rider)?;
        }
    }
    // removeAllContained.
    while let Some(&rider) = overlord(list, container, module).contained.first() {
        remove_from_contain_via_iterator(list, ctx, container, module, rider, d)?;
    }
    Ok(())
}

/// `OpenContain::onDie` of a `GarrisonContain`: its riders take their share
/// of damage, `killRidersWhoAreNotFreeToExit` is the base empty one, and
/// `GarrisonContain::removeAllContained` empties it (without exposing
/// stealth riders) after validating its rally point, each one leaving as
/// `onRemoving` says.
pub(crate) fn garrison_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &GarrisonContainModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    if !is_die_applicable(list, container, &d.open.die_mux, info) {
        return Ok(());
    }
    if d.open.damage_percentage_to_units > 0.0 {
        process_damage_to_contained_by(
            list,
            ctx,
            container,
            module,
            d.open.damage_percentage_to_units,
            d.open.is_burned_death_to_units,
        )?;
    }
    if !garrison(list, container, module)
        .contain
        .contained
        .is_empty()
    {
        validate_rally_point(list, ctx, container, module)?;
    }
    while let Some(&rider) = garrison(list, container, module).contain.contained.first() {
        remove_from_contain(list, ctx, container, rider)?;
    }
    // GarrisonContain::removeAllContained recalcs after the base removal.
    recalc_apparent_controlling_player(list, ctx, container, module)?;
    Ok(())
}

/// `OpenContain::onDie` of a bike (`RiderChangeContain`): as a transport's
/// (`killRidersWhoAreNotFreeToExit` is the transport's), but each rider
/// coming off is destroyed by `RiderChangeContain::onRemoving`, as the bike
/// is dead, before the rest of the transport's leaving.
pub(crate) fn rider_change_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    bike: usize,
    module: usize,
    d: &RiderChangeContainModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    let t = &d.transport;
    if !is_die_applicable(list, bike, &t.open.die_mux, info) {
        return Ok(());
    }
    if t.open.damage_percentage_to_units > 0.0 {
        process_damage_to_contained(list, ctx, bike, module, t)?;
    }
    for rider in overlord(list, bike, module).contained.clone() {
        if list.objects[rider].contained_by != Some(bike)
            || is_specific_rider_free_to_exit(list, ctx, bike, rider)?
        {
            continue;
        }
        if t.destroy_riders_who_are_not_free_to_exit {
            destroy_object(list, ctx, rider)?;
        } else {
            kill(list, ctx, rider)?;
        }
    }
    // removeAllContained, each by OpenContain::removeFromContainViaIterator.
    while let Some(&rider) = overlord(list, bike, module).contained.first() {
        let thing = &ctx.things.templates[list.objects[rider].template];
        let stealthy = kind_of!(thing, "STEALTH_GARRISON");
        let contain = overlord(list, bike, module);
        contain.contained.retain(|&r| r != rider);
        if stealthy {
            contain.stealth_units_contained -= 1;
        }
        // Asked after the rider left the list, as the original does.
        if is_enclosing_container_for(list, bike, module, rider) {
            register_object(list, rider);
            add_object_to_pathfind_map(list, ctx, rider);
            let position = list.objects[bike].position;
            set_position(list, ctx, rider, position)?;
        }
        let layer = list.objects[bike].layer;
        set_layer(list, ctx, rider, layer)?;
        if !list.objects[bike].effectively_dead {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "a rider leaving a living bike is not ported",
            ));
        }
        destroy_object(list, ctx, rider)?;
        on_removed_from(list, ctx, rider);
    }
    Ok(())
}

/// `OpenContain::processDamageToContained`, on a copy of the riders as
/// they may leave as they are hurt: a share of each one's greatest health
/// from the container, unresistable, then death if the share is all of it.
fn process_damage_to_contained(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &TransportContainModuleData,
) -> io::Result<()> {
    process_damage_to_contained_by(
        list,
        ctx,
        container,
        module,
        d.open.damage_percentage_to_units,
        d.open.is_burned_death_to_units,
    )
}

/// `processDamageToContained` of a share named by the caller, for any
/// container whose `getContainedItemsList` holds riders: a transport, an
/// Internet Center, a bike, a helix, an overlord (which passes the question
/// on to its first rider's contain when redirecting), a garrison, a plain
/// `OpenContain` or `MobNexusContain`, a heal pad or a tunnel or cave. An
/// empty container hurts nobody.
pub(crate) fn process_damage_to_contained_of(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    percent: f32,
) -> io::Result<()> {
    let Some(module) = contain_module_index(list, ctx, container) else {
        return Ok(());
    };
    let Some(data) = module_data(list, ctx, container, module) else {
        return Ok(());
    };
    let burned = open_contain_data(data).is_none_or(|open| open.is_burned_death_to_units);
    let riders = damage_to_contained_riders(list, ctx, container, module);
    process_damage_to_riders(list, ctx, container, &riders, percent, burned)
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

/// `getContainedItemsList` of the container: an overlord redirecting answers
/// with its first rider's contain; a plain `OpenContain` or
/// `MobNexusContain` and a heal pad answer with the objects naming the
/// container as theirs; a tunnel's or cave's are its tracker's.
fn damage_to_contained_riders(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
) -> Vec<usize> {
    let Some(data) = module_data(list, ctx, container, module) else {
        return Vec::new();
    };
    if matches!(
        data,
        ModuleData::OpenContain(_) | ModuleData::MobNexusContain(_)
    ) {
        return contained_by_riders(list, container);
    }
    if matches!(data, ModuleData::OverlordContain(_)) {
        if let ModuleState::Overlord(contain) = &list.objects[container].modules[module].state {
            if contain.redirection_activated {
                if let Some(&rider) = contain.contained.first() {
                    if let Some(inner) = contain_module_index(list, ctx, rider) {
                        return damage_to_contained_riders(list, ctx, rider, inner);
                    }
                }
            }
        }
    }
    match &list.objects[container].modules[module].state {
        ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
            contain.contained.clone()
        }
        ModuleState::Garrison(state) => state.contain.contained.clone(),
        ModuleState::ParachuteContain(p) => p.rider.into_iter().collect(),
        ModuleState::OpenContain { .. } | ModuleState::Cave(_) => match data {
            ModuleData::HealContain(_) => heal_riders(list, container),
            ModuleData::TunnelContain(_) | ModuleData::CaveContain(_) => {
                tunnel_system(list, ctx, container)
                    .map(|tunnels| tunnels.contained.clone())
                    .unwrap_or_default()
            }
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn process_damage_to_contained_by(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    percent: f32,
    burned: bool,
) -> io::Result<()> {
    let riders = open_contain(list, container, module).contained.clone();
    process_damage_to_riders(list, ctx, container, &riders, percent, burned)
}

/// `processDamageToContained` for the riders of a container whose list is
/// not kept in a transport state (those derived from `contained_by`).
fn process_damage_to_riders(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    riders: &[usize],
    percent: f32,
    burned: bool,
) -> io::Result<()> {
    let death = if burned { "BURNED" } else { "NORMAL" };
    for &rider in riders {
        let info = DamageInfo {
            damage_type: DAMAGE_TYPE_NAMES
                .iter()
                .position(|n| *n == "UNRESISTABLE")
                .expect("a damage type"),
            death_type: DEATH_NAMES
                .iter()
                .position(|n| *n == death)
                .expect("a death type"),
            source: Some(container),
            amount: crate::body::max_health(&list.objects[rider]) * percent,
            kill: false,
            status_type: 0,
        };
        attempt_damage(list, ctx, rider, &info)?;
        if !list.objects[rider].effectively_dead && percent == 1.0 {
            kill(list, ctx, rider)?;
        }
    }
    Ok(())
}

/// `TransportContain::isSpecificRiderFreeToExit`: `getAiFreeToExit` stops
/// anyone leaving a dead delivery craft, or one not over its target, or a
/// Chinook not landed, unless it drops riders that can rappel. Anyone may
/// leave what flies; otherwise a rider needs an AI and a locomotor that
/// can stand where the container is (an amphibious transport), on the
/// container's layer.
pub(crate) fn is_specific_rider_free_to_exit(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<bool> {
    // `GarrisonContain` does not override `OpenContain::reserveDoorForExit`,
    // which answers `DOOR_1` without asking this question. A garrison rider
    // may therefore leave even where no locomotor can stand (a cliff bunker),
    // because `exitObjectViaDoor` moves its start point to one that can.
    if garrison_module(list, ctx, container).is_some() {
        return Ok(true);
    }
    let thing = &ctx.things.templates[list.objects[container].template];
    if let Some(ai) = ai_module(list, container) {
        let ModuleKind::Behavior(i) = list.objects[container].modules[ai].kind else {
            unreachable!("an AI behavior");
        };
        if thing.behavior_modules[i].name == b"DeliverPayloadAIUpdate"
            && (list.objects[container].effectively_dead
                || !crate::ai::deliver::free_to_exit(list, container, ai))
        {
            return Ok(false);
        }
        if let ModuleState::Ai(state) = &list.objects[container].modules[ai].state {
            use crate::module::ChinookFlightStatus::{DoingCombatDrop, Landed};
            let rappels = kind_of!(
                &ctx.things.templates[list.objects[rider].template],
                "CAN_RAPPEL"
            );
            if state
                .chinook
                .is_some_and(|status| status != Landed && !(status == DoingCombatDrop && rappels))
            {
                return Ok(false);
            }
        }
        if current_locomotor_surfaces(list, ctx, container, ai)
            .is_some_and(|surfaces| surfaces & surface!("AIR") != 0)
        {
            return Ok(true);
        }
    }
    let Some(ai) = ai_module(list, rider) else {
        return Ok(false);
    };
    let Some(surfaces) = current_locomotor_surfaces(list, ctx, rider, ai) else {
        return Ok(false);
    };
    Ok(valid_movement_terrain_on_layer(
        list,
        list.objects[container].layer,
        surfaces,
        list.objects[container].position,
    ))
}

/// `OpenContain::orderAllPassengersToIdle`: each rider with an AI is told
/// to idle (`ActiveBody::onSubdualChange` when a container is subdued).
pub fn order_all_passengers_to_idle(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
) -> io::Result<()> {
    // `getContainedItemsList` forwards while an overlord redirects.
    let riders = crate::ai::group::rider_list(list, ctx, container);
    for rider in riders {
        let has_ai = list.objects[rider]
            .modules
            .iter()
            .any(|m| matches!(m.state, ModuleState::Ai(_)));
        if has_ai {
            crate::ai_player::ai_idle_from(list, ctx, rider, CommandSource::Ai)?;
        }
    }
    Ok(())
}

/// `OpenContain::orderAllPassengersToHackInternet`: an Internet Center
/// whose subdual has cleared tells each `MONEY_HACKER` rider with an AI to
/// hack again (`ActiveBody::onSubdualChange`). `ai_hack_internet` handles a
/// rider without a `HackInternetAIUpdate`, as `privateHackInternet` does.
pub fn order_all_passengers_to_hack_internet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
) -> io::Result<()> {
    let riders = crate::ai::group::rider_list(list, ctx, container);
    for rider in riders {
        if !kind_of!(
            &ctx.things.templates[list.objects[rider].template],
            "MONEY_HACKER"
        ) {
            continue;
        }
        let Some(module) = list.objects[rider]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        else {
            continue;
        };
        crate::ai::hack::ai_hack_internet(list, ctx, rider, module, CommandSource::Ai)?;
    }
    Ok(())
}

/// `TransportContain::onCapture`, and `RiderChangeContain::onCapture`
/// which extends it unchanged. A captured transport that was sniped
/// (`DISABLED_UNMANNED`) puts everyone out at once, or the next one out
/// would take it back; otherwise every passenger is told to leave
/// through its AI, one update at a time. `capture::on_capture` calls this
/// for both `TransportContain` and `RiderChangeContain`.
pub fn transport_on_capture(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    old_owner: usize,
    new_owner: usize,
) -> io::Result<()> {
    if old_owner == new_owner {
        return Ok(());
    }
    if list.objects[container].disabled_mask & DISABLED_UNMANNED != 0 {
        // `removeAllContained()` without exposing stealth units.
        crate::capture::remove_all_contained(list, ctx, container, false)
    } else {
        order_all_passengers_to_exit(list, ctx, container, false)
    }
}

/// `OpenContain::orderAllPassengersToExit`, with the command source the
/// original caller passes. Callers whose retail source is `CMD_FROM_AI`
/// keep the plain form; the AI's `privateEvacuate` and
/// `AIGroup::groupEvacuate` use [`order_all_passengers_to_exit_from`].
pub fn order_all_passengers_to_exit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    instantly: bool,
) -> io::Result<()> {
    order_all_passengers_to_exit_from(list, ctx, container, instantly, CommandSource::Ai)
}

/// `OpenContain::orderAllPassengersToExit` with `commandSource`, with
/// `TunnelContain`'s override that does nothing for a player with no tunnel
/// system. Each rider with an AI is told to leave by this container; the original takes the
/// next rider before the AI can change the list, mirrored here by walking a
/// copy.
pub fn order_all_passengers_to_exit_from(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    instantly: bool,
    source: CommandSource,
) -> io::Result<()> {
    if has_tunnel_contain(list, ctx, container) && tunnel_system(list, ctx, container).is_none() {
        return Ok(());
    }
    // `getContainedItemsList` forwards while an overlord redirects.
    let riders = crate::ai::group::rider_list(list, ctx, container);
    for rider in riders {
        let Some(module) = ai_module(list, rider) else {
            continue;
        };
        if instantly {
            // `AIExitInstantlyState::onEnter` calls `exitObjectViaDoor`
            // directly, bypassing `isExitBusy` and the door reservation.
            exit_object_via_door(list, ctx, container, rider)?;
        } else {
            // `aiExit(getObject(), ...)`: out through this container, which
            // for a tunnel network is the tunnel told to evacuate rather
            // than the one the rider went in by.
            let id = list.objects[container].id;
            crate::ai::deliver::ai_exit_from(list, ctx, rider, module, source, Some(id))?;
        }
    }
    Ok(())
}

/// `TunnelContain::onCapture`: the tunnel changes which player's
/// `TunnelTracker` it belongs to, as `onTunnelDestroyed`/`onTunnelCreated`
/// would. The old tracker asserts that it holds nobody when its last
/// tunnel leaves (the original destroys them in a cave-in regardless),
/// and otherwise retargets those who came in by this one to the first
/// tunnel left. `OpenContain::onCapture` itself does nothing. The new
/// owner registers the tunnel even when it was the old owner's last one,
/// after the cave-in, as `onTunnelCreated` follows `onTunnelDestroyed`.
pub fn tunnel_on_capture(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    tunnel: usize,
    old_owner: usize,
    new_owner: usize,
) -> io::Result<()> {
    let id = list.objects[tunnel].id;
    let mut registered = false;
    let mut first = None;
    let mut riders = Vec::new();
    if let Some(tunnels) = ctx.players.players[old_owner].tunnel_system.as_mut() {
        if tunnels.tunnel_ids.contains(&id) {
            registered = true;
            tunnels.tunnel_ids.retain(|&other| other != id);
            first = tunnels.tunnel_ids.first().copied();
            riders = if first.is_none() {
                std::mem::take(&mut tunnels.contained)
            } else {
                tunnels.contained.clone()
            };
        }
    }
    if registered {
        if let Some(first) = first {
            if let Some(valid) = list.find(first) {
                for rider in riders {
                    if list.objects[rider].contained_by == Some(tunnel) {
                        on_contained_by(list, ctx, valid, rider, true);
                    }
                }
            }
        } else {
            // The old system's last tunnel: its riders cave in. The new
            // owner still registers the captured tunnel below, as
            // `onTunnelCreated` follows `onTunnelDestroyed` in the original.
            for rider in riders {
                on_removed_from(list, ctx, rider);
                crate::destroy::destroy_object(list, ctx, rider)?;
            }
        }
        if let Some(tunnels) = ctx.players.players[new_owner].tunnel_system.as_mut() {
            tunnels.tunnel_ids.push(id);
        }
    }
    Ok(())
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

/// `OverlordContain::getRedirectedContain`: the contain module of the first
/// rider, once a portable structure has turned the redirection on. None
/// while empty, while not redirecting, or when the first rider has no
/// contain of its own.
fn redirected_contain(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
) -> Option<(usize, usize)> {
    let ModuleState::Overlord(contain) = &list.objects[container].modules[module].state else {
        return None;
    };
    if !contain.redirection_activated {
        return None;
    }
    let &rider = contain.contained.first()?;
    contain_module_index(list, ctx, rider).map(|rider_module| (rider, rider_module))
}

/// `OverlordContain::getRedirectedContain`, asked whether there is one.
fn has_redirected_contain(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
) -> bool {
    redirected_contain(list, ctx, container, module).is_some()
}

/// The object's `OverlordContain` module, if it has one.
fn overlord_module(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Option<usize> {
    (0..list.objects[object].modules.len()).find(|&module| {
        matches!(
            module_data(list, ctx, object, module),
            Some(ModuleData::OverlordContain(_))
        )
    })
}

/// `OverlordContain::onDie`: with a contain on its rider, the rider dies before
/// the rest, so nothing is passed on to it in the middle of that. Then the
/// transport's.
pub(crate) fn overlord_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &OverlordContainModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    if has_redirected_contain(list, ctx, container, module) {
        let contain = overlord(list, container, module);
        contain.redirection_activated = false;
        let rider = contain.contained[0];
        kill(list, ctx, rider)?;
    }
    transport_on_die(list, ctx, container, module, &d.transport, info)
}

/// `OverlordContain::onDelete`: with a contain on its rider, the rider's
/// riders come out (through the rider's `removeAllContained`, in its list
/// order), then the rider does, so the base's deletion has nobody left to
/// destroy. Without one, the base destroys its riders as a transport's are.
pub(crate) fn overlord_on_delete(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &OverlordContainModuleData,
) -> io::Result<()> {
    if !has_redirected_contain(list, ctx, container, module) {
        return Ok(());
    }
    let rider = overlord(list, container, module).contained[0];
    // `getRedirectedContain()->removeAllContained()`.
    crate::capture::remove_all_contained(list, ctx, rider, false)?;
    overlord(list, container, module).redirection_activated = false;
    while let Some(&rider) = overlord(list, container, module).contained.first() {
        remove_from_contain_via_iterator(list, ctx, container, module, rider, &d.transport)?;
    }
    Ok(())
}

/// `friend_getRider`, the literal list's first rider: what
/// `OverlordContain::isEnclosingContainerFor` asks, never a redirected one.
pub(crate) fn first_contained_own(list: &ObjectList, container: usize) -> Option<usize> {
    for module in &list.objects[container].modules {
        match &module.state {
            ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
                return contain.contained.first().copied();
            }
            ModuleState::Garrison(state) => return state.contain.contained.first().copied(),
            _ => {}
        }
    }
    list.riders_of(container)
        .into_iter()
        .min_by_key(|&rider| (list.objects[rider].contained_by_frame, rider))
}

/// `OverlordContain::getRedirectedContain`'s rider: the first rider of a
/// redirecting overlord, when that rider has a contain.
pub(crate) fn redirected_rider(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> Option<usize> {
    let module = overlord_module(list, ctx, container)?;
    redirected_contain(list, ctx, container, module).map(|(rider, _)| rider)
}

/// `CaveContain`'s state, with `OpenContain`'s door.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaveState {
    pub cave_index: i32,
    /// `m_originalTeam`: the team to go back to when everyone has left.
    pub original_team: Option<usize>,
    pub need_to_run_on_build_complete: bool,
    pub door_close_countdown: u32,
}

impl CaveState {
    /// `CaveContain::onCreate`.
    pub(crate) fn new(cave_index: i32) -> Self {
        Self {
            cave_index,
            original_team: None,
            need_to_run_on_build_complete: true,
            door_close_countdown: 0,
        }
    }
}

/// The cave's state, if the object is one.
fn cave_state(list: &ObjectList, object: usize) -> Option<&CaveState> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Cave(cave) => Some(cave),
            _ => None,
        })
}

fn cave_state_mut(list: &mut ObjectList, object: usize) -> Option<&mut CaveState> {
    list.objects[object]
        .modules
        .iter_mut()
        .find_map(|m| match &mut m.state {
            ModuleState::Cave(cave) => Some(cave),
            _ => None,
        })
}

/// `CaveSystem::getTunnelTrackerForCaveIndex`.
fn cave_tracker(list: &ObjectList, index: i32) -> Option<&TunnelTracker> {
    list.cave_trackers
        .get(usize::try_from(index).ok()?)?
        .as_ref()
}

fn cave_tracker_mut(list: &mut ObjectList, index: i32) -> Option<&mut TunnelTracker> {
    list.cave_trackers
        .get_mut(usize::try_from(index).ok()?)?
        .as_mut()
}

/// `CaveSystem::registerNewCave`: a tracker for the index, if it has none.
fn register_new_cave(list: &mut ObjectList, index: i32) {
    let Ok(slot) = usize::try_from(index) else {
        return;
    };
    if slot >= list.cave_trackers.len() {
        list.cave_trackers.resize(slot + 1, None);
    }
    list.cave_trackers[slot].get_or_insert_with(TunnelTracker::default);
}

/// `CaveContain::onBuildComplete`, once: the cave joins the tracker of its index.
pub(crate) fn cave_on_build_complete(list: &mut ObjectList, object: usize) {
    let id = list.objects[object].id;
    let Some(cave) = cave_state_mut(list, object) else {
        return;
    };
    if !cave.need_to_run_on_build_complete {
        return;
    }
    cave.need_to_run_on_build_complete = false;
    let index = cave.cave_index;
    register_new_cave(list, index);
    if let Some(tracker) = cave_tracker_mut(list, index) {
        tracker.tunnel_ids.push(id);
    }
}

/// `CaveSystem::canSwitchIndexToIndex`: neither may have anyone inside.
fn can_switch_cave_index(list: &ObjectList, old: i32, new: i32) -> bool {
    [old, new]
        .iter()
        .all(|&index| cave_tracker(list, index).is_none_or(|tracker| tracker.contained.is_empty()))
}

/// `CaveContain::tryToSetCaveIndex`: leave one set of joined caves for
/// another, if both are empty.
pub fn try_to_set_cave_index(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    new_index: i32,
) -> io::Result<()> {
    let Some(old) = cave_state(list, object).map(|cave| cave.cave_index) else {
        return Ok(());
    };
    if !can_switch_cave_index(list, old, new_index) {
        return Ok(());
    }
    on_tunnel_destroyed(list, ctx, object)?;
    let id = list.objects[object].id;
    cave_state_mut(list, object).expect("a cave").cave_index = new_index;
    register_new_cave(list, new_index);
    if let Some(tracker) = cave_tracker_mut(list, new_index) {
        tracker.tunnel_ids.push(id);
    }
    Ok(())
}

/// `CaveContain::onDie`: one still being built never registered.
pub(crate) fn cave_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    if list.objects[object].status & crate::object::OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
        return Ok(());
    }
    on_tunnel_destroyed(list, ctx, object)
}

/// `CaveContain::changeTeamOnAllConnectedCaves`: joined caves are taken and
/// given back together.
fn change_team_on_all_connected_caves(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    cave: usize,
    new_team: Option<usize>,
    set_original_teams: bool,
) -> io::Result<()> {
    let index = cave_state(list, cave).expect("a cave").cave_index;
    let ids = cave_tracker(list, index).map_or(Vec::new(), |t| t.tunnel_ids.clone());
    for id in ids {
        let Some(current) = list.find(id) else {
            continue;
        };
        let team = list.objects[current].team;
        let Some(state) = cave_state_mut(list, current) else {
            continue;
        };
        state.original_team = set_original_teams.then_some(team);
        if let Some(team) = new_team {
            crate::capture::defect(list, ctx, current, team)?;
        }
    }
    Ok(())
}

/// The tracker a tunnel or cave shares: a tunnel's controlling player's, or
/// that of a cave's index.
fn tunnel_system<'a>(
    list: &'a ObjectList,
    ctx: &'a NewObjectContext<'_>,
    tunnel: usize,
) -> Option<&'a TunnelTracker> {
    if let Some(cave) = cave_state(list, tunnel) {
        return cave_tracker(list, cave.cave_index);
    }
    let player = controlling_player(list, ctx, tunnel);
    ctx.players.players[player].tunnel_system.as_ref()
}

fn tunnel_system_mut<'a>(
    list: &'a mut ObjectList,
    ctx: &'a mut NewObjectContext<'_>,
    tunnel: usize,
) -> Option<&'a mut TunnelTracker> {
    if let Some(index) = cave_state(list, tunnel).map(|cave| cave.cave_index) {
        return cave_tracker_mut(list, index);
    }
    let player = controlling_player(list, ctx, tunnel);
    ctx.players.players[player].tunnel_system.as_mut()
}

/// What `TunnelTracker::xfer` leaves for `TunnelTracker::loadPostProcess`:
/// the contain IDs as the file lists them, and `m_tunnelCount`, which the
/// port derives from `tunnel_ids.len()` instead of caching.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TunnelTrackerPending {
    pub contain_ids: Vec<crate::object::ObjectId>,
    pub tunnel_count: u32,
}

impl TunnelTracker {
    /// `TunnelTracker::xfer` (`reference/ea-TunnelTracker.cpp:310-355`).
    ///
    /// The retail 1.04 layout is version 1, the tunnel ID list, the contain
    /// count and IDs, then the tunnel count. `m_curNemesisID` and
    /// `m_nemesisTimestamp` are not in the file, so the destination's values
    /// stay as they were on load. The contain IDs cannot be resolved until
    /// `CHUNK_GameLogic` has made the objects, so loading returns them in
    /// [`TunnelTrackerPending`] for [`tunnel_tracker_load_post_process`].
    pub fn xfer(
        &mut self,
        list: &ObjectList,
        xfer: &mut dyn Xfer,
    ) -> io::Result<TunnelTrackerPending> {
        xfer_tunnel_tracker(self, list, xfer)
    }
}

/// `TunnelTracker::xfer`'s save and load halves.
///
/// The community version 2 that drops the trailing tunnel count is not the
/// target; `RETAIL_COMPATIBLE_XFER_SAVE` keeps version 1 and the count
/// (`reference/community-TunnelTracker.cpp:440-510`).
pub fn xfer_tunnel_tracker(
    tracker: &mut TunnelTracker,
    list: &ObjectList,
    xfer: &mut dyn Xfer,
) -> io::Result<TunnelTrackerPending> {
    let saving = xfer.mode() == XferMode::Save;

    // Resolve the port's object indexes to IDs before writing anything, so
    // an index that no longer names a live object fails without a partial
    // record. Retail's `m_containList` already holds objects.
    let file_contain_ids = if saving {
        tracker
            .contained
            .iter()
            .map(|&object| {
                list.objects.get(object).map(|o| o.id).ok_or_else(|| {
                    invalid_data(format!(
                        "a tunnel tracker contains a missing object index {object}"
                    ))
                })
            })
            .collect::<io::Result<Vec<_>>>()?
    } else {
        Vec::new()
    };
    let file_tunnel_count = if saving {
        u32::try_from(tracker.tunnel_ids.len())
            .map_err(|_| invalid_data("a tunnel tracker has more tunnel IDs than fit in a u32"))?
    } else {
        0
    };

    let mut version: XferVersion = 1;
    xfer.xfer_version(&mut version, 1)?;

    // `XferLoad::xferSTLObjectIDList` starts with an empty list. The port's
    // helper rejects a nonempty destination, so clear it as the load does.
    if !saving {
        tracker.tunnel_ids.clear();
    }
    xfer.xfer_stl_object_id_list(&mut tracker.tunnel_ids)?;

    let mut contain_count = i32::try_from(file_contain_ids.len())
        .map_err(|_| invalid_data("a tunnel tracker contains more objects than fit in an Int"))?;
    xfer.xfer_int(&mut contain_count)?;

    if saving {
        for mut id in file_contain_ids {
            xfer.xfer_object_id(&mut id)?;
        }
        let mut tunnel_count = file_tunnel_count;
        xfer.xfer_unsigned_int(&mut tunnel_count)?;
        return Ok(TunnelTrackerPending {
            contain_ids: Vec::new(),
            tunnel_count,
        });
    }

    if contain_count < 0 {
        return Err(invalid_data(format!(
            "a tunnel tracker's contain count {contain_count} is negative"
        )));
    }
    let mut contain_ids = Vec::new();
    for _ in 0..contain_count {
        let mut id = crate::object::INVALID_ID;
        xfer.xfer_object_id(&mut id)?;
        contain_ids.push(id);
    }
    let mut tunnel_count = 0;
    xfer.xfer_unsigned_int(&mut tunnel_count)?;
    Ok(TunnelTrackerPending {
        contain_ids,
        tunnel_count,
    })
}

/// `TunnelTracker::loadPostProcess` (`reference/ea-TunnelTracker.cpp:360-390`):
/// resolve the file's contain IDs through `ObjectList` and rebuild
/// `contained` as object indexes in file order. A missing object throws
/// `SC_INVALID_DATA`, which is an [`io::ErrorKind::InvalidData`] here. The
/// resolved indexes go into a local vector first, so a failure leaves the
/// tracker's list as it was.
pub fn tunnel_tracker_load_post_process(
    tracker: &mut TunnelTracker,
    pending: TunnelTrackerPending,
    list: &ObjectList,
) -> io::Result<()> {
    if !tracker.contained.is_empty() {
        return Err(invalid_data(
            "a tunnel tracker's contain list should be empty before load post processing",
        ));
    }
    let mut contained = Vec::new();
    for id in pending.contain_ids {
        let Some(object) = list.find(id) else {
            return Err(invalid_data(format!(
                "a tunnel tracker's saved contain ID {id} names no object"
            )));
        };
        contained.push(object);
    }
    tracker.contained = contained;
    Ok(())
}

fn invalid_data(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// A `TunnelContain` or `CaveContain`, whose riders are on a shared tracker.
pub(crate) fn has_tunnel_contain(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> bool {
    (0..list.objects[object].modules.len()).any(|module| {
        matches!(
            module_data(list, ctx, object, module),
            Some(ModuleData::TunnelContain(_) | ModuleData::CaveContain(_))
        )
    })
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

/// `TransportContain::isExitBusy`: exits are spaced out, and some wait to
/// be down. Any other container inherits `OpenContain`'s false: a
/// garrison, a bike, a tunnel or a heal pad.
pub(crate) fn is_exit_busy(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> io::Result<bool> {
    if has_tunnel_contain(list, ctx, container) {
        return Ok(false);
    }
    // `RiderChangeContain::isExitBusy` always extends to FALSE.
    if exit_transport_module(list, ctx, container).is_some_and(|(module, _)| {
        matches!(
            module_data(list, ctx, container, module),
            Some(ModuleData::RiderChangeContain(_))
        )
    }) {
        return Ok(false);
    }
    // `GarrisonContain` does not override `OpenContain::isExitBusy`, which
    // always answers FALSE: every rider may leave on its next update.
    if garrison_module(list, ctx, container).is_some() {
        return Ok(false);
    }
    let Some((module, d)) = transport_module(list, ctx, container) else {
        // `OpenContain::isExitBusy` itself, which every other container
        // inherits. Its exit may still stop by name where that is not
        // ported.
        return Ok(false);
    };
    // `isAboveTerrain()` measures from the container's layer, as in
    // `onRemoving`.
    if d.is_delay_exit_in_air && crate::ai::height_above_terrain(list, ctx, container)? > 0.0 {
        return Ok(true);
    }
    let (ModuleState::Transport(contain) | ModuleState::Overlord(contain)) =
        &list.objects[container].modules[module].state
    else {
        unreachable!("a transport's state");
    };
    Ok(ctx.frame < contain.frame_exit_not_busy)
}

/// `OpenContain::exitObjectViaDoor`: gone, the door open for its time, and
/// out by the next of its exit paths.
pub(crate) fn exit_object_via_door(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    if has_tunnel_contain(list, ctx, container) {
        let module = (0..list.objects[container].modules.len())
            .find(|&module| {
                matches!(
                    module_data(list, ctx, container, module),
                    Some(ModuleData::TunnelContain(_) | ModuleData::CaveContain(_))
                )
            })
            .expect("a tunnel's module");
        return exit_tunnel(list, ctx, container, module, rider);
    }
    // `GarrisonContain::exitObjectViaDoor` is its own path: no exit bones,
    // door countdown or exit path cycling.
    if let Some((module, d)) = garrison_module(list, ctx, container) {
        return exit_garrison_via_door(list, ctx, container, module, rider, d);
    }
    // `HealContain` inherits `OpenContain::exitObjectViaDoor`; its door and
    // exit path are the ones `HealContain::update` sends its riders through
    // when they are fully healed.
    if let Some((module, d)) = heal_module(list, ctx, container) {
        return exit_heal(list, ctx, container, module, rider, d);
    }
    let Some((module, d)) = exit_transport_module(list, ctx, container) else {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "leaving a container other than a transport is not ported",
        ));
    };
    // `OpenContain::removeFromContain` only removes a rider this container
    // really contains; a bike's new rider, evacuated with the one it
    // replaces before `onContainedBy`, stays on the list, while the rest of
    // the exit still runs for it.
    if list.objects[rider].contained_by == Some(container) {
        remove_from_contain_via_iterator(list, ctx, container, module, rider, d)?;
    } else if list.objects[rider].contained_by.is_some() {
        // An activated Overlord's exit order names the Overlord, but the
        // rider is on its redirected rider's list; `removeFromContain`
        // forwards there.
        remove_from_contain(list, ctx, container, rider)?;
    }
    overlord(list, container, module).door_close_countdown = d.open.door_open_time;
    if d.open.door_open_time != 0 {
        let c = &mut list.objects[container].module_conditions;
        *c = (*c & !condition_bit("DOOR_1_CLOSING")) | condition_bit("DOOR_1_OPENING");
    }
    let exits = d.open.number_of_exit_paths;
    if exits <= 0 {
        add_object_to_pathfind_map(list, ctx, rider);
        return Ok(());
    }
    let which = overlord(list, container, module).which_exit_path;
    let (start, end) = if exits > 1 {
        overlord(list, container, module).which_exit_path = which % exits + 1;
        (
            format!("ExitStart{which:02}").into_bytes(),
            format!("ExitEnd{which:02}").into_bytes(),
        )
    } else {
        (b"ExitStart".to_vec(), b"ExitEnd".to_vec())
    };
    leave_by_exit_path(list, ctx, container, rider, &start, &end)
}

/// `GarrisonContain::exitObjectViaDoor`: unlike the base class, the rider
/// does not use art's exit bones, door countdown or exit paths. It leaves
/// the contain (off its garrison or station point), then starts at the
/// building's center — moved forward or back by its major radius when the
/// rider's locomotor cannot stand there, as for a cliff bunker — and walks
/// to that place from there. A script may instead set the disposition to
/// left or right: the rider then starts in a random pocket beside the
/// building, in its local frame, and walks far out to that side.
fn exit_garrison_via_door(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
    d: &GarrisonContainModuleData,
) -> io::Result<()> {
    let enclosing = d.is_enclosing_container;
    // `removeFromContain(exitObj)`, which is `removeFromContainViaIterator`
    // plus `GarrisonContain::onRemoving`: off its point, held flags clear,
    // and the building's apparent controlling player recalculated.
    // `OpenContain::removeFromContain` returns at once for a rider this
    // building does not contain (`ea-OpenContain.cpp:393-411`), so a stale
    // exit order for a rider already out only runs the rest of the exit.
    let contained = list.objects[rider].contained_by == Some(container)
        && garrison(list, container, module)
            .contain
            .contained
            .contains(&rider);
    if contained {
        remove_from_garrison(list, ctx, container, module, rider)?;
    }

    let mut start = list.objects[container].position;
    let angle = list.objects[container].orientation;

    // A rider coming out of a cliff bunker may start inside the cliff.
    // `AIUpdateInterface::getCurLocomotor` is null before the AI has one.
    if let Some(ai) = ai_module(list, rider) {
        if let Some(surfaces) = current_locomotor_surfaces(list, ctx, rider, ai) {
            if !valid_movement_terrain(list, surfaces, start) {
                let offset = list.objects[container].geometry.major_radius;
                start[0] -= iron_dunes_core::fast_math::x87_mul_ext(
                    offset,
                    iron_dunes_core::fast_math::x87_sin_cos_ext(angle).1,
                );
                start[1] -= iron_dunes_core::fast_math::x87_mul_ext(
                    offset,
                    iron_dunes_core::fast_math::x87_sin_cos_ext(angle).0,
                );
                if !valid_movement_terrain(list, surfaces, start) {
                    start[0] += iron_dunes_core::fast_math::x87_mul_ext(
                        2.0 * offset,
                        iron_dunes_core::fast_math::x87_sin_cos_ext(angle).1,
                    );
                    start[1] += iron_dunes_core::fast_math::x87_mul_ext(
                        2.0 * offset,
                        iron_dunes_core::fast_math::x87_sin_cos_ext(angle).0,
                    );
                    if !valid_movement_terrain(list, surfaces, start) {
                        start = list.objects[container].position;
                    }
                }
            }
        }
    }

    let disposition = garrison(list, container, module).evac_disposition;
    let mut end;
    if disposition == EVAC_TO_LEFT || disposition == EVAC_TO_RIGHT {
        let scalar = if disposition == EVAC_TO_LEFT {
            1.0
        } else {
            -1.0
        };
        let half_length = list.objects[container].geometry.major_radius;
        let half_width = list.objects[container].geometry.minor_radius;
        // A rectangular pocket acts as the doorway; the walk-to point is
        // well out to the side so the riders spread out.
        let door_x = ctx.random.real_f32(-half_length / 4.0, half_length / 4.0);
        let door_y = ctx.random.real_f32(half_width / 2.0, half_width * 2.0) * scalar;
        let walk_x = ctx.random.real_f32(-half_length, half_length);
        let walk_y = half_width * 10.0 * scalar;
        let transform = object_transform(list, container);
        start = transform.transform_vector([door_x, door_y, 0.0]);
        end = transform.transform_vector([walk_x, walk_y, 0.0]);
        set_position(list, ctx, rider, start)?;
        set_orientation(list, ctx, rider, angle)?;
    } else {
        // EVAC_BURST_FROM_CENTER, and any other value: an enclosing
        // garrison puts its rider at the center, on the ground rather than
        // at a station point's height. A non-enclosing garrison already put
        // its rider on the ground at its station in `onRemoving`, and this
        // path leaves it there.
        if enclosing {
            let ground = ground_height(ctx.terrain, start[0], start[1]);
            set_position(list, ctx, rider, [start[0], start[1], ground])?;
        }
        set_orientation(list, ctx, rider, angle)?;
        end = start;
    }
    add_object_to_pathfind_map(list, ctx, rider);
    if let Some(ai) = ai_module(list, rider) {
        let _ = adjust_to_possible_destination(list, ctx, rider, &mut end)?;
        let id = list.objects[container].id;
        ai_follow_path(
            list,
            ctx,
            rider,
            ai,
            vec![end],
            id,
            CommandSource::Ai,
            false,
        )?;
        let layer = crate::object::layer_for_destination(list, ctx, end)?;
        update_goal(list, ctx, rider, end, layer)?;
    }
    // `GarrisonContain::exitObjectViaDoor` recalculates once more after
    // sending the rider out.
    recalc_apparent_controlling_player(list, ctx, container, module)?;
    Ok(())
}

/// The end of `OpenContain::exitObjectViaDoor` with exit paths: the object
/// goes to the art's start bone facing the container's way and on its layer,
/// and is added to the pathfinder's map. A unit ignores no obstacle, ignores
/// collisions for a second, and heads for the end bone, moved to the nearest
/// place it can stand, twice over (no rally point is ever set here): it
/// follows that path, ignoring the container, and claims its end. While it
/// starts to follow, it cannot fall, or it would not path. A vehicle container
/// whose AI is idle leaves the pathfinder's map and comes back first.
fn leave_by_exit_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    exit: usize,
    start_bone: &[u8],
    end_bone: &[u8],
) -> io::Result<()> {
    let physics = physics_module(list, ctx, exit);
    let can_fall = physics.is_some_and(|p| {
        matches!(&list.objects[exit].modules[p].state,
            ModuleState::Physics(physics) if physics.flags & ALLOW_TO_FALL != 0)
    });
    let Some((ai, end, _)) = place_at_exit(list, ctx, container, exit, start_bone, end_bone)?
    else {
        return Ok(());
    };
    let set_fall = |list: &mut ObjectList, on: bool| {
        if let Some(p) = physics {
            if let ModuleState::Physics(physics) = &mut list.objects[exit].modules[p].state {
                if on {
                    physics.flags |= ALLOW_TO_FALL;
                } else {
                    physics.flags &= !ALLOW_TO_FALL;
                }
            }
        }
    };
    set_fall(list, false);
    let id = list.objects[container].id;
    // Twice over in case units stack up, then `m_rallyPoint` when one was
    // set (`OpenContain::exitObjectViaDoor`, reference/ea-OpenContain.cpp:1024-1029).
    let mut path = vec![end, end];
    if let Some(rally) = contain_rally_point(list, ctx, container) {
        path.push(rally);
    }
    ai_follow_path(list, ctx, exit, ai, path, id, CommandSource::Ai, false)?;
    let layer = crate::object::layer_for_destination(list, ctx, end)?;
    update_goal(list, ctx, exit, end, layer)?;
    set_fall(list, can_fall);
    Ok(())
}

/// `OpenContain::exitObjectInAHurry`'s exit path, for a tunnel network
/// guard leaving to fight: as [`leave_by_exit_path`], but without the
/// allow-to-fall toggle, with the bone's own end ahead of the adjusted
/// one, and through `doQuickExit`, so the rider's state stays as it is
/// (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/
/// Object/Contain/OpenContain.cpp:1060-1136`).
fn leave_in_a_hurry(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    exit: usize,
    start_bone: &[u8],
    end_bone: &[u8],
) -> io::Result<()> {
    let Some((ai, end, bone_end)) =
        place_at_exit(list, ctx, container, exit, start_bone, end_bone)?
    else {
        return Ok(());
    };
    let mut path = vec![bone_end, end];
    if let Some(rally) = contain_rally_point(list, ctx, container) {
        path.push(rally);
    }
    crate::ai::moving::do_quick_exit(list, ctx, exit, ai, path)?;
    let layer = crate::object::layer_for_destination(list, ctx, end)?;
    update_goal(list, ctx, exit, end, layer)
}

/// What `place_at_exit` leaves for the exit path: the rider's AI module,
/// its adjusted end and the end bone's own position.
type ExitPlacement = (usize, [f32; 3], [f32; 3]);

/// The start of both `OpenContain` exits: the rider stands at the start
/// bone facing as the container does, on its layer, and goes into the
/// pathfind map. With an AI, an idle vehicle container leaves the map,
/// and the rider forgets the obstacle it ignored, ignores collisions for a
/// second and has the end bone adjusted to a place it can stand. Returns
/// the AI module, the adjusted end and the bone's own end.
fn place_at_exit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    exit: usize,
    start_bone: &[u8],
    end_bone: &[u8],
) -> io::Result<Option<ExitPlacement>> {
    let start = single_logical_bone_position(list, ctx, container, start_bone)?;
    let mut end = single_logical_bone_position(list, ctx, container, end_bone)?;
    let bone_end = end;
    let angle = list.objects[container].orientation;
    set_position(list, ctx, exit, start)?;
    set_orientation(list, ctx, exit, angle)?;
    list.objects[exit].layer = list.objects[container].layer;
    add_object_to_pathfind_map(list, ctx, exit);
    let Some(ai) = ai_module(list, exit) else {
        return Ok(None);
    };
    let thing = &ctx.things.templates[list.objects[container].template];
    // `ChinookAIUpdate::isIdle` asks its container now whether anyone wants
    // to enter or leave it, and the rider leaving is still in `AIExitState`
    // here (`OpenContain::onObjectWantsToEnterOrExit`, cleared in its
    // `onExit`), so a landed Chinook stays on the pathfind map.
    let container_idle =
        ai_module(list, container).is_some_and(|m| crate::ai::is_idle_now(list, container, m));
    if container_idle && kind_of!(thing, "VEHICLE") {
        let at = list.objects[container].position;
        crate::pathfind::remove_unit_from_pathfind_map(list, ctx, container)?;
        crate::pathfind::update_pos(list, ctx, container, at)?;
        let layer = crate::object::layer_for_destination(list, ctx, at)?;
        update_goal(list, ctx, container, at, layer)?;
    }
    let frame = ctx.frame;
    let ModuleState::Ai(state) = &mut list.objects[exit].modules[ai].state else {
        unreachable!("an AI module");
    };
    state.ignore_obstacle = crate::object::INVALID_ID;
    state.ignore_collisions_until = frame + LOGICFRAMES_PER_SECOND;
    adjust_to_possible_destination(list, ctx, exit, &mut end)?;
    Ok(Some((ai, end, bone_end)))
}

/// `addToContain` of whatever container the delivery reaches, the capacity
/// asked: the virtual dispatch a delivery's way in takes, so an Overlord's
/// redirection, an Internet Center's auto-hack and the other overrides all
/// run.
pub fn add_to_transport(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    if !is_valid_for_entering(list, ctx, container, rider, true)? {
        return Ok(());
    }
    add_entering(list, ctx, container, rider)
}

fn not_enterable(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("entering {what} is not ported"),
    )
}

/// A container's contain module and whether it is a kind that may be entered,
/// for the two questions a unit trying to enter asks of it.
fn enterable<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    container: usize,
) -> io::Result<Option<(usize, &'a ModuleData)>> {
    let o = &list.objects[container];
    let nuggets = &ctx.things.templates[o.template].behavior_modules;
    for (module, m) in o.modules.iter().enumerate() {
        let ModuleKind::Behavior(i) = m.kind else {
            continue;
        };
        if nuggets[i].is_contain() {
            return Ok(module_data(list, ctx, container, module).map(|data| (module, data)));
        }
    }
    Ok(None)
}

/// `isValidContainerFor`, with its overrides, by the kind of container; a
/// heal pad is asked by itself ([`open_is_valid_for_rider`]), and those not
/// entered yet are named.
pub(crate) fn is_valid_for_entering(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
    check_capacity: bool,
) -> io::Result<bool> {
    let Some((module, data)) = enterable(list, ctx, container)? else {
        return Ok(false);
    };
    let transport = |d, kind| {
        is_valid_container_for(list, container, module, rider, d, kind, ctx, check_capacity)
    };
    Ok(match data {
        ModuleData::TransportContain(d) => transport(d, Kind::Transport),
        ModuleData::InternetHackContain(d) => transport(&d.transport, Kind::InternetHack),
        ModuleData::RiderChangeContain(d) => transport(&d.transport, Kind::RiderChange(d)),
        ModuleData::GarrisonContain(d) => {
            garrison_is_valid(list, ctx, container, rider, d, check_capacity)
        }
        ModuleData::HealContain(d) => open_is_valid_for_rider(list, ctx, container, rider, &d.open),
        ModuleData::OverlordContain(d) => {
            // `OverlordContain::isValidContainerFor` forwards to the contain
            // of its first rider while redirecting.
            if let Some((rider_container, _)) = redirected_contain(list, ctx, container, module) {
                return is_valid_for_entering(list, ctx, rider_container, rider, check_capacity);
            }
            transport(&d.transport, Kind::Overlord(d))
        }
        // `HelixContain::isValidContainerFor`: a portable structure is
        // valid while the Helix carries none; everyone else asks the
        // transport.
        ModuleData::HelixContain(d) => transport(&d.transport, Kind::Helix),
        // TunnelTracker::isValidContainerFor: all units but aircraft.
        ModuleData::TunnelContain(_) | ModuleData::CaveContain(_) => {
            let thing = &ctx.things.templates[list.objects[rider].template];
            let tunnels = tunnel_system(list, ctx, container);
            tunnels.is_some_and(|t| {
                !kind_of!(thing, "AIRCRAFT")
                    && (!check_capacity || (t.contained.len() as i32) < ctx.max_tunnel_capacity)
            })
        }
        // `ParachuteContain::isValidContainerFor`: one rider whatever the
        // capacity check asks.
        ModuleData::ParachuteContain(d) => {
            crate::parachute::is_valid_container_for(list, ctx, container, module, rider, d)
        }
        _ => return Err(not_enterable("this kind of container")),
    })
}

/// `OpenContain::isValidContainerFor`: the kinds, and the relationship of the
/// rider to the container.
fn open_is_valid_for_rider(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
    open: &iron_dunes_data::module::OpenContainModuleData,
) -> bool {
    let thing = &ctx.things.templates[list.objects[rider].template];
    if thing.kind_of & open.allow_inside_kind_of == 0
        || thing.kind_of & open.forbid_inside_kind_of != 0
    {
        return false;
    }
    match relationship(list, ctx, rider, container) {
        Relationship::Allies => open.allow_allies_inside,
        Relationship::Enemies => open.allow_enemies_inside,
        Relationship::Neutral => open.allow_neutral_inside,
    }
}

/// `GarrisonContain::isValidContainerFor`: nothing dead, nor really damaged
/// unless it stands until destroyed; no one who may not garrison; and room.
fn garrison_is_valid(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
    d: &GarrisonContainModuleData,
    check_capacity: bool,
) -> bool {
    if !open_is_valid_for_rider(list, ctx, container, rider, &d.open) {
        return false;
    }
    let o = &list.objects[container];
    let thing = &ctx.things.templates[o.template];
    if crate::body::health(o) <= 0.0
        || (crate::body::damage_state(list, container) == BODY_REALLY_DAMAGED
            && !kind_of!(thing, "GARRISONABLE_UNTIL_DESTROYED"))
    {
        return false;
    }
    if kind_of!(
        &ctx.things.templates[list.objects[rider].template],
        "NO_GARRISON"
    ) {
        return false;
    }
    !check_capacity || contain_count(list, ctx, container) < d.open.contain_max as usize
}

/// `getContainMax`, by the kind of container; those not entered yet are named.
pub(crate) fn get_contain_max(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> io::Result<i32> {
    let Some((module, data)) = enterable(list, ctx, container)? else {
        return Ok(0);
    };
    Ok(match data {
        ModuleData::TransportContain(d) => d.slot_capacity,
        ModuleData::InternetHackContain(d) => d.transport.slot_capacity,
        ModuleData::RiderChangeContain(d) => d.transport.slot_capacity,
        ModuleData::GarrisonContain(d) => d.open.contain_max,
        ModuleData::HealContain(d) => d.open.contain_max,
        ModuleData::OverlordContain(d) => {
            // `OverlordContain::getContainMax` forwards to the contain of its
            // first rider while redirecting.
            if let Some((rider, _)) = redirected_contain(list, ctx, container, module) {
                return get_contain_max(list, ctx, rider);
            }
            d.transport.slot_capacity
        }
        ModuleData::HelixContain(d) => d.transport.slot_capacity,
        ModuleData::TunnelContain(_) | ModuleData::CaveContain(_) => ctx.max_tunnel_capacity,
        // `OpenContain::getContainMax`.
        ModuleData::ParachuteContain(d) => d.open.contain_max,
        _ => return Err(not_enterable("this kind of container")),
    })
}

/// `getContainerPipsToShow` and the infantry among
/// `getContainedItemsList`, for `Drawable::drawContained`: the slots, those
/// in use (`getContainCount` plus `getExtraSlotsInUse`) and the infantry
/// riders. None where the original returns false: a bike, a Helix without
/// `ShouldDrawPips`, an Overlord not redirecting to a rider's contain, and
/// a kind of container whose maximum is not ported. Only reads.
pub(crate) fn container_pips(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> Option<(i32, i32, usize)> {
    let (module, data) = enterable(list, ctx, container).ok()??;
    match data {
        ModuleData::RiderChangeContain(_) => return None,
        ModuleData::HelixContain(d) if !d.draw_pips => return None,
        ModuleData::OverlordContain(_) => {
            let (rider, _) = redirected_contain(list, ctx, container, module)?;
            return container_pips(list, ctx, rider);
        }
        _ => {}
    }
    let total = get_contain_max(list, ctx, container).ok()?;
    let extra = match &list.objects[container].modules[module].state {
        ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
            contain.extra_slots_in_use
        }
        _ => 0,
    };
    let full = contain_count(list, ctx, container) as i32 + extra;
    // `getContainedItemsList`: a Helix's portable structure is not on it.
    let riders = if has_tunnel_contain(list, ctx, container) {
        tunnel_system(list, ctx, container).map_or_else(Vec::new, |t| t.contained.clone())
    } else {
        match &list.objects[container].modules[module].state {
            ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
                contain.contained.clone()
            }
            ModuleState::Garrison(state) => state.contain.contained.clone(),
            _ => contained_by_riders(list, container),
        }
    };
    let infantry = riders
        .iter()
        .filter(|&&r| kind_of!(&ctx.things.templates[list.objects[r].template], "INFANTRY"))
        .count();
    Some((total, full, infantry))
}

/// `addToContain` of a unit entering, without asking: the kind of container
/// decides how.
pub(crate) fn add_entering(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    let Some((module, data)) = enterable(list, ctx, container)? else {
        return Ok(());
    };
    match data {
        ModuleData::TransportContain(d) => {
            add_to_contain(list, container, module, rider, d, Kind::Transport, ctx)
        }
        ModuleData::InternetHackContain(d) => add_to_contain(
            list,
            container,
            module,
            rider,
            &d.transport,
            Kind::InternetHack,
            ctx,
        ),
        ModuleData::RiderChangeContain(d) => add_to_contain(
            list,
            container,
            module,
            rider,
            &d.transport,
            Kind::RiderChange(d),
            ctx,
        ),
        ModuleData::HelixContain(d) => add_to_contain(
            list,
            container,
            module,
            rider,
            &d.transport,
            Kind::Helix,
            ctx,
        ),
        ModuleData::GarrisonContain(d) => add_to_garrison(list, ctx, container, module, rider, d),
        ModuleData::HealContain(_) => add_to_heal(list, ctx, container, rider),
        ModuleData::OverlordContain(d) => {
            // `OverlordContain::addToContain` forwards to the contain of its
            // first rider while redirecting.
            if let Some((rider_container, _)) = redirected_contain(list, ctx, container, module) {
                return add_entering(list, ctx, rider_container, rider);
            }
            add_to_contain(
                list,
                container,
                module,
                rider,
                &d.transport,
                Kind::Overlord(d),
                ctx,
            )
        }
        ModuleData::TunnelContain(_) | ModuleData::CaveContain(_) => {
            add_to_tunnel(list, ctx, container, rider)
        }
        ModuleData::ParachuteContain(_) => {
            crate::parachute::add_to_contain(list, ctx, container, module, rider)
        }
        _ => Err(not_enterable("this kind of container")),
    }
}

/// The list `OpenContain::onCollide` walks: the collided module's own
/// `m_containList`, which is a transport's or overlord's contained list, a
/// garrison's, or the objects a heal pad holds. A tunnel or cave keeps its
/// riders on the tunnel tracker, not on the module's list, so it sees none.
fn on_collide_riders(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> Vec<usize> {
    let o = &list.objects[container];
    let nuggets = &ctx.things.templates[o.template].behavior_modules;
    let Some(module) = o
        .modules
        .iter()
        .position(|m| matches!(m.kind, ModuleKind::Behavior(i) if nuggets[i].is_contain()))
    else {
        return Vec::new();
    };
    match &o.modules[module].state {
        ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
            contain.contained.clone()
        }
        ModuleState::Garrison(state) => state.contain.contained.clone(),
        ModuleState::OpenContain { .. } => match contain_module_data(list, ctx, container) {
            Some(ModuleData::HealContain(_)) => heal_riders(list, container),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// `OpenContain::onCollide`: only an AI object trying to enter this one, once
/// riders of other players are put out, and with room. The original advances
/// its iterator before the rider can change the list; the riders are copied
/// first for the same reason.
pub(crate) fn on_collide(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    other: usize,
) -> io::Result<()> {
    let Some(ai) = ai_module(list, other) else {
        return Ok(());
    };
    let ModuleState::Ai(state) = &list.objects[other].modules[ai].state else {
        unreachable!("an AI module");
    };
    // `AIUpdateInterface::getEnterTarget` (`ea-AIUpdate.cpp:4292-4302`): in
    // `AI_ENTER`, `AI_GUARD_TUNNEL_NETWORK` or `AI_GET_REPAIRED`, the
    // machine's goal object. A tunnel guard's return stage, an
    // `AIEnterState`, keeps the tunnel as that goal, so the guard goes in
    // when it touches the tunnel. The port has no `AI_GET_REPAIRED` state.
    let id = list.objects[container].id;
    let enter_target = match state.machine.as_ref() {
        Some(machine) => match &machine.state {
            crate::module::AiStateId::Enter(enter) => enter.goal,
            crate::module::AiStateId::Guard(guard) if guard.tunnel_network => machine.goal_object,
            _ => crate::object::INVALID_ID,
        },
        None => crate::object::INVALID_ID,
    };
    if enter_target != id {
        return Ok(());
    }
    let them = controlling_player(list, ctx, other);
    let riders = on_collide_riders(list, ctx, container);
    for rider in riders {
        if controlling_player(list, ctx, rider) == them {
            continue;
        }
        // `removeFromContain(rider, TRUE)` and the AI path both expose a
        // stealthed garrison rider before it leaves; the AI path cannot take
        // the flag, so `markAsDetected` comes first.
        if kind_of!(
            &ctx.things.templates[list.objects[rider].template],
            "STEALTH_GARRISON"
        ) {
            crate::stealth::mark_as_detected_by_ability(list, ctx, rider)?;
        }
        if let Some(module) = ai_module(list, rider) {
            crate::ai::deliver::ai_exit_from(list, ctx, rider, module, CommandSource::Ai, None)?;
        } else {
            remove_from_contain(list, ctx, container, rider)?;
        }
    }
    if is_valid_for_entering(list, ctx, container, other, true)? {
        add_entering(list, ctx, container, other)?;
    }
    Ok(())
}

/// `OpenContain::addToContain` of a `TunnelContain` or `CaveContain`, then its
/// `onContaining`: on the shared list, out of the world and held. The first
/// into a set of caves takes them all for its player
/// (`recalcApparentControllingPlayer`).
fn add_to_tunnel(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    if crate::sticky_bomb::stopped_by_booby_trap(list, ctx, container, rider)? {
        return Ok(());
    }
    if list.objects[rider].contained_by.is_some() {
        return Ok(());
    }
    if let Some(tunnels) = tunnel_system_mut(list, ctx, container) {
        tunnels.contained.push(rider);
    }
    remove_obj_from_world(list, ctx, rider)?;
    // `TunnelContain::onContaining` begins with `OpenContain::onContaining`:
    // the container's `SoundEnter` (a tunnel's load sounds stay enabled).
    open_contain_on_containing(list, ctx, container, true);
    set_disabled(list, rider, DISABLED_HELD, ctx);
    // `TunnelContain::onContaining`'s `recordUnitEnteredTunnelNetwork()`;
    // `CaveContain`'s records nothing.
    if matches!(
        contain_module_data(list, ctx, container),
        Some(ModuleData::TunnelContain(_))
    ) {
        let player = controlling_player(list, ctx, rider);
        if let Some(stats) = crate::academy::stats(ctx, player) {
            stats.units_entered_tunnel_network += 1;
        }
    }
    let team = list.objects[container].team;
    if let Some(cave) = cave_state_mut(list, container) {
        if cave.original_team.is_none() {
            cave.original_team = Some(team);
        }
        if contain_count(list, ctx, container) == 1 {
            let player = controlling_player(list, ctx, rider);
            let team = ctx.players.players[player].default_team;
            change_team_on_all_connected_caves(list, ctx, container, team, true)?;
        }
    }
    // `TunnelContain::onContaining`: `OpenContain::addToContain` calls it
    // after taking the rider out of the world and before `onContainedBy`
    // records the container, so this look is made while the rider is still
    // outdoors. `onContainedBy` then queues that look's undo along with the
    // old one (`reference/ea-TunnelContain.cpp:201-213`,
    // `reference/ea-OpenContain.cpp:340-365`).
    handle_partition_cell_maintenance(list, ctx, rider);
    on_contained_by(list, ctx, container, rider, true);
    // `doLoadSound`, after `onContainedBy`.
    if let Some(module) = tunnel_contain_module(list, ctx, container) {
        open_contain_load_sound(list, ctx, container, module, true, true);
    }
    Ok(())
}

/// The container's `TunnelContain` or `CaveContain` module.
fn tunnel_contain_module(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> Option<usize> {
    (0..list.objects[container].modules.len()).find(|&module| {
        matches!(
            module_data(list, ctx, container, module),
            Some(ModuleData::TunnelContain(_) | ModuleData::CaveContain(_))
        )
    })
}

/// `OpenContain::addToContain` of a `HealContain`: no transport state, so
/// the riders are only marked contained by the pad, out of the world, and
/// `redeployOccupants` puts every rider, the new one last in the list, at
/// the fire points (at its center without any). The base `onContaining`
/// and `onContainedBy` follow; the load sound is the client's.
fn add_to_heal(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    if crate::sticky_bomb::stopped_by_booby_trap(list, ctx, container, rider)? {
        return Ok(());
    }
    if list.objects[rider].contained_by.is_some() {
        return Ok(());
    }
    remove_obj_from_world(list, ctx, rider)?;
    let mut riders = heal_riders(list, container);
    riders.push(rider);
    let (module, d) = heal_module(list, ctx, container).expect("a HealContain");
    let in_turret = d.open.passengers_in_turret;
    put_at_fire_points(list, ctx, container, module, &riders, in_turret)?;
    let layer = list.objects[container].layer;
    set_layer(list, ctx, rider, layer)?;
    on_contained_by(list, ctx, container, rider, true);
    Ok(())
}

/// The riders of a `HealContain`: the objects naming it as their container,
/// in the order they entered. The original keeps its own insertion-ordered
/// list; the frame each rider entered stands in for it, ties in object order.
fn heal_riders(list: &ObjectList, container: usize) -> Vec<usize> {
    contained_by_riders(list, container)
}

/// The objects naming `container` as theirs, in the order they entered. The
/// original keeps its own insertion-ordered list; the frame each rider
/// entered stands in for it, ties in object order. Plain `OpenContain` and
/// `MobNexusContain` keep no state of their own in this port, so this is
/// their contained list too.
pub(crate) fn contained_by_riders(list: &ObjectList, container: usize) -> Vec<usize> {
    let mut riders = list.riders_of(container);
    riders.sort_by_key(|&rider| (list.objects[rider].contained_by_frame, rider));
    riders
}

/// `HealContain::update`: `OpenContain::update` redeploys the riders when
/// the pad's model condition has changed since it last looked
/// (`monitorConditionChanges`, reference/ea-OpenContain.cpp:200-218) and
/// counts its door down; then each rider heals, and one that has been
/// inside `TimeForFullHeal` frames is put out through a door.
pub(crate) fn update_heal(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &HealContainModuleData,
) -> io::Result<()> {
    let condition = model_condition(list, ctx, container)?;
    let ModuleState::OpenContain {
        condition_state, ..
    } = &mut list.objects[container].modules[module].state
    else {
        unreachable!("a HealContain's state");
    };
    if condition != *condition_state {
        // Redeployed before the new condition is recorded, as retail does.
        redeploy_occupants(list, ctx, container)?;
        let ModuleState::OpenContain {
            condition_state, ..
        } = &mut list.objects[container].modules[module].state
        else {
            unreachable!("a HealContain's state");
        };
        *condition_state = condition;
    }
    update_door(list, container, module);
    for rider in heal_riders(list, container) {
        let done = do_heal(list, ctx, container, rider, d.frames_for_full_heal)?;
        if done {
            exit_heal(list, ctx, container, module, rider, d)?;
        }
    }
    Ok(())
}

/// `HealContain::doHeal`: on the completion frame set the health to max;
/// before it, give it `maxHealth / framesForFullHeal`. The healing comes
/// from the pad (`m_sourceID` is its ID).
fn do_heal(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
    frames_for_full_heal: u32,
) -> io::Result<bool> {
    let o = &list.objects[rider];
    let done = ctx.frame.wrapping_sub(o.contained_by_frame) >= frames_for_full_heal;
    let max = crate::body::max_health(o);
    let amount = if done {
        max
    } else {
        max / frames_for_full_heal as f32
    };
    crate::body::attempt_healing(list, ctx, rider, amount, Some(container))?;
    Ok(done)
}

/// `OpenContain::onDie` of a `HealContain` (it adds no override): with an
/// applicable die mux, the riders take their share of damage, the base
/// `killRidersWhoAreNotFreeToExit` does nothing, and `removeAllContained`
/// puts each one back in the world at the pad, in entry order.
pub(crate) fn heal_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    d: &HealContainModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    if !is_die_applicable(list, container, &d.open.die_mux, info) {
        return Ok(());
    }
    if d.open.damage_percentage_to_units > 0.0 {
        let riders = heal_riders(list, container);
        process_damage_to_riders(
            list,
            ctx,
            container,
            &riders,
            d.open.damage_percentage_to_units,
            d.open.is_burned_death_to_units,
        )?;
    }
    for rider in heal_riders(list, container) {
        remove_heal_rider(list, ctx, container, rider)?;
    }
    Ok(())
}

/// `OpenContain::exitObjectViaDoor` of a `HealContain`: out of the list,
/// the door open for its time, then the object at the art's `ExitStart`
/// bone (or its position when the art is not loaded) and following the
/// path to `ExitEnd`. Several exit paths are not ported.
fn exit_heal(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
    d: &HealContainModuleData,
) -> io::Result<()> {
    remove_heal_rider(list, ctx, container, rider)?;
    let (door_open_time, exits) = (d.open.door_open_time, d.open.number_of_exit_paths);
    *door_close_countdown(list, container, module) = door_open_time;
    if door_open_time != 0 {
        let c = &mut list.objects[container].module_conditions;
        *c = (*c & !condition_bit("DOOR_1_CLOSING")) | condition_bit("DOOR_1_OPENING");
    }
    if exits <= 0 {
        add_object_to_pathfind_map(list, ctx, rider);
        return Ok(());
    }
    if exits > 1 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a heal container's several exit paths are not ported",
        ));
    }
    leave_by_exit_path(list, ctx, container, rider, b"ExitStart", b"ExitEnd")
}

/// `OpenContain::removeFromContainViaIterator` of a `HealContain`: back in
/// the world at the pad's center and layer, then the rider's
/// `onRemovedFrom`. The base `onRemoving` is only the exit sound.
fn remove_heal_rider(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    if list.objects[rider].contained_by != Some(container) {
        return Ok(());
    }
    register_object(list, rider);
    add_object_to_pathfind_map(list, ctx, rider);
    let (position, layer) = (
        list.objects[container].position,
        list.objects[container].layer,
    );
    set_position(list, ctx, rider, position)?;
    set_layer(list, ctx, rider, layer)?;
    on_removed_from(list, ctx, rider);
    Ok(())
}

/// `TunnelTracker::onTunnelDestroyed`, if the tunnel is registered, as it
/// dies or is deleted: with no tunnels left, everyone inside dies in the
/// cave-in; otherwise those who came in by this one have come in by the
/// first left.
pub(crate) fn on_tunnel_destroyed(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    tunnel: usize,
) -> io::Result<()> {
    let id = list.objects[tunnel].id;
    let Some(tunnels) = tunnel_system_mut(list, ctx, tunnel) else {
        return Ok(());
    };
    if !tunnels.tunnel_ids.contains(&id) {
        return Ok(());
    }
    tunnels.tunnel_ids.retain(|&other| other != id);
    let first = tunnels.tunnel_ids.first().copied();
    let riders = if first.is_none() {
        std::mem::take(&mut tunnels.contained)
    } else {
        tunnels.contained.clone()
    };
    let Some(first) = first else {
        for rider in riders {
            on_removed_from(list, ctx, rider);
            crate::destroy::destroy_object(list, ctx, rider)?;
        }
        return Ok(());
    };
    if let Some(valid) = list.find(first) {
        for rider in riders {
            if list.objects[rider].contained_by == Some(tunnel) {
                on_contained_by(list, ctx, valid, rider, true);
            }
        }
    }
    Ok(())
}

/// `TunnelTracker::updateNemesis`, with what `getCurNemesis` found.
fn update_nemesis_of(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    tunnels: &mut TunnelTracker,
    current: Option<usize>,
    target: usize,
) {
    let thing = &ctx.things.templates[list.objects[target].template];
    let can_be = ["VEHICLE", "STRUCTURE", "INFANTRY", "AIRCRAFT"]
        .iter()
        .any(|kind| is_kind_of(thing, kind));
    match current {
        None if can_be => {
            tunnels.cur_nemesis = list.objects[target].id;
            tunnels.nemesis_timestamp = ctx.frame;
        }
        Some(nemesis) if nemesis == target => tunnels.nemesis_timestamp = ctx.frame,
        _ => {}
    }
}

/// `TunnelTracker::updateNemesis`, of a tunnel's system.
fn update_tunnel_nemesis(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    tunnel: usize,
    target: usize,
) {
    let current = current_tunnel_nemesis(list, ctx, tunnel);
    let Some(mut tunnels) = tunnel_system(list, ctx, tunnel).cloned() else {
        return;
    };
    update_nemesis_of(list, ctx, &mut tunnels, current, target);
    if let Some(system) = tunnel_system_mut(list, ctx, tunnel) {
        *system = tunnels;
    }
}

/// `TunnelTracker::updateNemesis`, of a player's system.
pub(crate) fn update_player_tunnel_nemesis(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    target: usize,
) {
    let current = player_tunnel_nemesis(list, ctx, player);
    let Some(mut tunnels) = ctx.players.players[player].tunnel_system.take() else {
        return;
    };
    update_nemesis_of(list, ctx, &mut tunnels, current, target);
    ctx.players.players[player].tunnel_system = Some(tunnels);
}

/// The nemesis, if one remembered for four seconds can be seen and is alive.
fn living_nemesis(list: &ObjectList, now: u32, nemesis: u32, stamp: u32) -> Option<usize> {
    if nemesis == crate::object::INVALID_ID || stamp + 4 * 30 < now {
        return None;
    }
    list.find(nemesis).filter(|&target| {
        let o = &list.objects[target];
        let hidden = o.status & status_bit!("STEALTHED") != 0
            && o.status & (status_bit!("DETECTED") | status_bit!("DISGUISED")) == 0;
        !hidden && !o.effectively_dead
    })
}

/// `TunnelTracker::getCurNemesis`, of a tunnel's system.
pub(crate) fn current_tunnel_nemesis(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    tunnel: usize,
) -> Option<usize> {
    let tunnels = tunnel_system(list, ctx, tunnel)?;
    let target = living_nemesis(
        list,
        ctx.frame,
        tunnels.cur_nemesis,
        tunnels.nemesis_timestamp,
    );
    if target.is_none() {
        if let Some(tunnels) = tunnel_system_mut(list, ctx, tunnel) {
            tunnels.cur_nemesis = crate::object::INVALID_ID;
        }
    }
    target
}

/// `TunnelTracker::getCurNemesis`, of a player's system.
pub(crate) fn player_tunnel_nemesis(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> Option<usize> {
    let now = ctx.frame;
    let tunnels = ctx.players.players[player].tunnel_system.as_mut()?;
    let target = living_nemesis(list, now, tunnels.cur_nemesis, tunnels.nemesis_timestamp);
    if target.is_none() {
        tunnels.cur_nemesis = crate::object::INVALID_ID;
    }
    target
}

/// `TunnelContain::update`, with `OpenContain`'s: the door, then healing all in
/// the system (`healObjects`), and an enemy that hit this one lately is the
/// system's nemesis.
pub(crate) fn update_tunnel(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    tunnel: usize,
    module: usize,
    d: &TunnelContainModuleData,
) -> io::Result<()> {
    update_door(list, tunnel, module);
    let Some(tunnels) = tunnel_system(list, ctx, tunnel) else {
        return Ok(());
    };
    let frames = d.frames_for_full_heal;
    for rider in tunnels.contained.clone() {
        let o = &list.objects[rider];
        let max = crate::body::max_health(o);
        let amount = if ctx.frame.wrapping_sub(o.contained_by_frame) as f32 >= frames {
            max
        } else {
            max / frames
        };
        crate::body::attempt_healing(list, ctx, rider, amount, None)?;
    }
    let o = &list.objects[tunnel];
    let Some(ModuleState::ActiveBody(body)) = o.body.map(|m| &o.modules[m].state) else {
        return Ok(());
    };
    if body.last_damage_timestamp != 0xffff_ffff
        && body.last_damage_timestamp.wrapping_add(30) > ctx.frame
    {
        if let Some(attacker) = list.find(crate::body::last_damage_source(o)) {
            if relationship(list, ctx, tunnel, attacker) == Relationship::Enemies {
                update_tunnel_nemesis(list, ctx, tunnel, attacker);
            }
        }
    }
    Ok(())
}

/// `GarrisonContain::loadStationGarrisonPoints`: its `STATION` bones as a
/// pristine garrisoned building has them, all vacant. Up to its capacity.
fn load_station_garrison_points(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &GarrisonContainModuleData,
) -> io::Result<()> {
    let damage = condition_bit("REALLYDAMAGED")
        | condition_bit("RUBBLE")
        | condition_bit("SPECIAL_DAMAGED")
        | condition_bit("DAMAGED");
    let condition = (crate::art::model_condition(list, ctx, container)? & !damage)
        | condition_bit("GARRISONED");
    let max = d.open.contain_max.max(0) as usize;
    let bones = crate::art::pristine_bone_transforms_for_condition(
        list, ctx, container, condition, b"STATION", 1, max,
    );
    let transform = object_transform(list, container);
    let state = garrison(list, container, module);
    state.stations = bones?
        .iter()
        .map(|bone| {
            (
                transform.bone_pos_to_world_retail(bone.translation()),
                crate::object::INVALID_ID,
            )
        })
        .collect();
    state.stations_loaded = true;
    Ok(())
}

/// `GarrisonContain::positionObjectsAtStationGarrisonPoints`: each stays at the
/// station it has, or takes a vacant one (`pickAStationForMe`), from next time on.
fn position_objects_at_stations(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &GarrisonContainModuleData,
) -> io::Result<()> {
    if !garrison(list, container, module).stations_loaded {
        load_station_garrison_points(list, ctx, container, module, d)?;
    }
    for rider in garrison(list, container, module).contain.contained.clone() {
        let id = list.objects[rider].id;
        let state = garrison(list, container, module);
        match state.stations.iter().find(|(_, occupant)| *occupant == id) {
            Some(&(position, _)) => set_position(list, ctx, rider, position)?,
            None => {
                if let Some(vacant) = state
                    .stations
                    .iter_mut()
                    .find(|(_, occupant)| *occupant == crate::object::INVALID_ID)
                {
                    vacant.1 = id;
                }
            }
        }
    }
    Ok(())
}

/// `OpenContain::addToContain` of a `GarrisonContain`, then its
/// `onContaining`: held, with a garrisoned weapon; the building can attack and
/// joins the rider's player. An enclosing one's riders go to its center, out of
/// the world; another's stay in sight, at its station points.
fn add_to_garrison(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
    d: &GarrisonContainModuleData,
) -> io::Result<()> {
    if crate::sticky_bomb::stopped_by_booby_trap(list, ctx, container, rider)? {
        return Ok(());
    }
    if list.objects[rider].contained_by.is_some() {
        return Ok(());
    }
    let enclosing = d.is_enclosing_container;
    let thing = &ctx.things.templates[list.objects[rider].template];
    let player = controlling_player(list, ctx, rider);
    let contain = &mut garrison(list, container, module).contain;
    contain.contained.push(rider);
    if kind_of!(thing, "STEALTH_GARRISON") {
        contain.stealth_units_contained += 1;
    }
    contain.player_entered_mask = 1 << player;
    if enclosing {
        remove_obj_from_world(list, ctx, rider)?;
    }
    // `OpenContain::addToContain` redeploys before `onContaining`, which
    // begins with `OpenContain::onContaining`.
    redeploy_garrison(list, ctx, container, module, d)?;
    let load_sounds = garrison(list, container, module)
        .contain
        .load_sounds_enabled;
    open_contain_on_containing(list, ctx, container, load_sounds);
    set_disabled(list, rider, DISABLED_HELD, ctx);
    list.objects[container].status |= status_bit!("CAN_ATTACK");
    crate::weapon::set_weapon_bonus_condition(
        list,
        ctx,
        rider,
        WEAPONBONUSCONDITION_GARRISONED,
        true,
    )?;
    if enclosing {
        let position = list.objects[container].position;
        set_position(list, ctx, rider, position)?;
    }
    // `recordBuildingGarrisoned()`.
    let player = controlling_player(list, ctx, rider);
    if let Some(stats) = crate::academy::stats(ctx, player) {
        stats.structures_garrisoned += 1;
    }
    recalc_apparent_controlling_player(list, ctx, container, module)?;
    if !enclosing && !garrison(list, container, module).stations_loaded {
        load_station_garrison_points(list, ctx, container, module, d)?;
    }
    // `Object::onContainedBy` masks the rider only when
    // `GarrisonContain::isEnclosingContainerFor` (its module's
    // `IsEnclosingContainer`) says so: a fire base's riders stay targetable.
    on_contained_by(list, ctx, container, rider, enclosing);
    // `doLoadSound`, after `onContainedBy`.
    let load_sounds = load_sounds_enabled(list, container, module);
    open_contain_load_sound(list, ctx, container, module, true, load_sounds);
    Ok(())
}

/// `GarrisonContain::recalcApparentControllingPlayer`: the first time, the
/// building's team is remembered; it then joins its first rider's player, or
/// with no one inside goes back. The garrison points it would load are read
/// when a rider has something to shoot at, which is not ported.
fn recalc_apparent_controlling_player(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
) -> io::Result<()> {
    let own_team = list.objects[container].team;
    let state = garrison(list, container, module);
    let original = *state.original_team.get_or_insert(own_team);
    let team = match state.contain.contained.first().copied() {
        Some(rider) => {
            let player = controlling_player(list, ctx, rider);
            ctx.players.players[player].default_team
        }
        None => Some(original),
    };
    if let Some(team) = team {
        crate::capture::set_team(list, ctx, container, team)?;
    }
    Ok(())
}

/// `OpenContain::removeFromContainViaIterator` of a `GarrisonContain`, then
/// its `onRemoving`: no longer held or with its garrisoned weapon, and with
/// the last gone the building goes back to its team and cannot attack. A
/// stealthed rider is not exposed as it dies. Those at fire points are not
/// ported, so none is at one.
fn remove_from_garrison(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
) -> io::Result<()> {
    let thing = &ctx.things.templates[list.objects[rider].template];
    let contain = &mut garrison(list, container, module).contain;
    contain.contained.retain(|&r| r != rider);
    if kind_of!(thing, "STEALTH_GARRISON") {
        contain.stealth_units_contained -= 1;
    }
    let empty = contain.contained.is_empty();
    let enclosing = match module_data(list, ctx, container, module) {
        Some(ModuleData::GarrisonContain(d)) => d.is_enclosing_container,
        _ => true,
    };
    // `doUnloadSound`, then onRemoving: off its fire point, after
    // `OpenContain::onRemoving`.
    open_contain_load_sound(list, ctx, container, module, false, true);
    open_contain_on_removing(list, ctx, container, rider);
    if enclosing {
        remove_from_point(list, ctx, container, module, rider, None)?;
    }
    if enclosing {
        register_object(list, rider);
        add_object_to_pathfind_map(list, ctx, rider);
    }
    let (position, layer) = (
        list.objects[container].position,
        list.objects[container].layer,
    );
    if enclosing {
        set_position(list, ctx, rider, position)?;
    }
    set_layer(list, ctx, rider, layer)?;
    if !enclosing {
        // removeObjectFromStationPoint, down to the ground.
        let id = list.objects[rider].id;
        for station in &mut garrison(list, container, module).stations {
            if station.1 == id {
                station.1 = crate::object::INVALID_ID;
            }
        }
        let [x, y, _] = list.objects[rider].position;
        let ground = ground_height(ctx.terrain, x, y);
        set_position(list, ctx, rider, [x, y, ground])?;
    }
    crate::weapon::set_weapon_bonus_condition(
        list,
        ctx,
        rider,
        WEAPONBONUSCONDITION_GARRISONED,
        false,
    )?;
    clear_disabled(list, rider, DISABLED_HELD, ctx);
    if empty {
        if let Some(team) = garrison(list, container, module).original_team.take() {
            crate::capture::set_team(list, ctx, container, team)?;
        }
        list.objects[container].status &= !crate::death::status_bit("CAN_ATTACK");
    }
    recalc_apparent_controlling_player(list, ctx, container, module)?;
    on_removed_from(list, ctx, rider);
    Ok(())
}

/// `GarrisonContain::update`, with `OpenContain`'s: the entered mask clears
/// and the door closes, and the dead leave. Riders are matched to stations or
/// fire points (whose positions are loaded on first need rather than as the
/// first rider enters; they depend only on the building's art), and
/// redeployed as the model changes. A healing garrison heals each
/// rider from no source, and a mobile garrison whose object is mobile moves
/// each rider to the container's position.
pub(crate) fn update_garrison(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &GarrisonContainModuleData,
) -> io::Result<u32> {
    garrison(list, object, module).contain.player_entered_mask = 0;
    // monitorConditionChanges: a changed model redeploys the riders.
    let condition = crate::art::model_condition(list, ctx, object)?;
    if condition != garrison(list, object, module).condition_state {
        redeploy_garrison(list, ctx, object, module, d)?;
        garrison(list, object, module).condition_state = condition;
    }
    update_door(list, object, module);
    let riders = garrison(list, object, module).contain.contained.clone();
    for &rider in &riders {
        if list.objects[rider].effectively_dead {
            remove_from_garrison(list, ctx, object, module, rider)?;
        }
    }
    match_garrison(list, ctx, object, module, d)?;
    if d.heal_objects {
        heal_garrison_objects(list, ctx, object, module, d.frames_for_full_heal)?;
    }
    let thing = &ctx.things.templates[list.objects[object].template];
    let mobile = !kind_of!(thing, "IMMOBILE") && list.objects[object].disabled_mask == 0;
    if d.mobile_garrison && mobile {
        move_objects_with_me(list, ctx, object, module)?;
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `GarrisonContain::matchObjectsToGarrisonPoints`: riders of a container
/// that keeps them in sight stay at their stations; an enclosing one's move
/// between its fire points.
fn match_garrison(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &GarrisonContainModuleData,
) -> io::Result<()> {
    if !d.is_enclosing_container {
        position_objects_at_stations(list, ctx, container, module, d)
    } else {
        match_objects_to_garrison_points(list, ctx, container, module)
    }
}

/// `GarrisonContain::redeployOccupants`, as a rider enters, as the model
/// changes and as the building moves or its turret turns
/// (`containReactToTransformChange`): the station points are forgotten and
/// reloaded from the current art, every rider is matched again, and each
/// fire point's rider keeps the frame it was first placed. Forgetting the
/// stations deals them out again in the riders' order, so riders move up
/// into a station someone left.
fn redeploy_garrison(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &GarrisonContainModuleData,
) -> io::Result<()> {
    let placed: Vec<GarrisonPoint> = garrison(list, container, module)
        .points
        .as_ref()
        .map(|p| p.data.iter().flatten().copied().collect())
        .unwrap_or_default();
    garrison(list, container, module).stations_loaded = false;
    match_garrison(list, ctx, container, module, d)?;
    if garrison(list, container, module).points.is_none() {
        return Ok(());
    }
    for point in placed {
        let Some(rider) = list.find(point.object) else {
            continue;
        };
        if let Some(index) = point_index_of(list, container, module, rider) {
            if let Some(data) = points(list, container, module).data[index].as_mut() {
                data.place_frame = point.place_frame;
            }
        }
    }
    Ok(())
}

/// `GarrisonContain::healObjects`.
fn heal_garrison_objects(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    frames_for_full_heal: f32,
) -> io::Result<()> {
    for rider in garrison(list, container, module).contain.contained.clone() {
        heal_single_object(list, ctx, rider, frames_for_full_heal)?;
    }
    Ok(())
}

/// `GarrisonContain::healSingleObject`: before the rider has been inside
/// `framesForFullHeal` frames it gains `maxHealth / framesForFullHeal`
/// each frame; from then on its health is set to max to be sure. The
/// healing source is unset in this path (unlike a transport's regen).
fn heal_single_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    rider: usize,
    frames_for_full_heal: f32,
) -> io::Result<()> {
    let o = &list.objects[rider];
    let max = crate::body::max_health(o);
    let elapsed = ctx.frame.wrapping_sub(o.contained_by_frame) as f32;
    let amount = if elapsed >= frames_for_full_heal {
        max
    } else {
        max / frames_for_full_heal
    };
    crate::body::attempt_healing(list, ctx, rider, amount, None)
}

/// `GarrisonContain::moveObjectsWithMe`: each rider goes to the container's
/// position.
fn move_objects_with_me(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
) -> io::Result<()> {
    let position = list.objects[container].position;
    for rider in garrison(list, container, module).contain.contained.clone() {
        set_position(list, ctx, rider, position)?;
    }
    Ok(())
}

/// `Object::onDestroy`'s `removeFromContain`: a destroyed rider says
/// goodbye to its container. An activated `OverlordContain` forwards
/// unconditionally to the contain of its first rider.
pub(crate) fn remove_from_contain(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    // `OverlordContain::removeFromContain` forwards to the contain of its
    // first rider while redirecting.
    if let Some(module) = overlord_module(list, ctx, container) {
        if let Some((rider_container, _)) = redirected_contain(list, ctx, container, module) {
            return remove_from_contain(list, ctx, rider_container, rider);
        }
    }
    remove_from_contain_own(list, ctx, container, rider)
}

/// `TransportContain::removeFromContain` apart from an Overlord's
/// forwarding: the container's own list. A Helix's portable structure was
/// never on the list, so the Helix only forgets which object it carried.
pub(crate) fn remove_from_contain_own(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    // `HelixContain::removeFromContain`: its portable structure is not in
    // the contained list, so leaving only clears the Helix's designation.
    if let Some(module) = helix_module(list, ctx, container) {
        if kind_of!(
            &ctx.things.templates[list.objects[rider].template],
            "PORTABLE_STRUCTURE"
        ) && helix_portable_id(list, container, module) == Some(list.objects[rider].id)
        {
            set_helix_portable_id(list, container, module, None);
            return Ok(());
        }
    }
    if let Some((module, d)) = crate::parachute::parachute_module(list, ctx, container) {
        if crate::parachute::rider_of(list, container) == Some(rider) {
            crate::parachute::remove_from_contain(list, ctx, container, module, d, rider)?;
        }
        return Ok(());
    }
    if has_tunnel_contain(list, ctx, container) {
        return tunnel_on_removing(list, ctx, container, rider);
    }
    if let Some(module) = list.objects[container]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Garrison(_)))
    {
        if garrison(list, container, module)
            .contain
            .contained
            .contains(&rider)
        {
            remove_from_garrison(list, ctx, container, module, rider)?;
        }
        return Ok(());
    }
    if let Some(ModuleData::HealContain(_)) = contain_module_data(list, ctx, container) {
        return remove_heal_rider(list, ctx, container, rider);
    }
    // A bike's rider being destroyed as it comes off is no longer listed.
    let bike = (0..list.objects[container].modules.len()).find(|&m| {
        matches!(
            module_data(list, ctx, container, m),
            Some(ModuleData::RiderChangeContain(_))
        )
    });
    if let Some(module) = bike {
        if !overlord(list, container, module).contained.contains(&rider) {
            return Ok(());
        }
    }
    let Some((module, d)) = exit_transport_module(list, ctx, container) else {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a rider leaving other than a plain transport is not ported",
        ));
    };
    if overlord(list, container, module).contained.contains(&rider) {
        remove_from_contain_via_iterator(list, ctx, container, module, rider, d)?;
    }
    Ok(())
}

/// `OpenContain::removeFromContainViaIterator` for a transport, then `TransportContain::onRemoving` and
/// `Object::onRemovedFrom`. No unit is exposed as it comes out. The
/// drawable's `LOADED` follows the list; the exit sounds are the client's.
fn remove_from_contain_via_iterator(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
    d: &TransportContainModuleData,
) -> io::Result<()> {
    let things = ctx.things;
    let thing = &things.templates[list.objects[rider].template];
    let contain = overlord(list, container, module);
    contain.contained.retain(|&r| r != rider);
    if kind_of!(thing, "STEALTH_GARRISON") {
        contain.stealth_units_contained -= 1;
    }
    // addOrRemoveObjFromWorld, adding. `isEnclosingContainerFor` is asked
    // after the rider left the list (`reference/ea-OpenContain.cpp:643-662`),
    // so an Overlord no longer counts a rider that has become its first as
    // its unenclosed addon: a pilot that was second comes back into the
    // partition (sw12craft x5-oasis-2v2, 18891).
    if is_enclosing_container_for(list, container, module, rider) {
        add_obj_to_world(list, ctx, rider)?;
    }
    let (position, layer) = (
        list.objects[container].position,
        list.objects[container].layer,
    );
    set_position(list, ctx, rider, position)?;
    set_layer(list, ctx, rider, layer)?;

    // `doUnloadSound`, before `onRemoving`.
    open_contain_load_sound(list, ctx, container, module, false, true);
    // `RiderChangeContain::onRemoving` (reference/ea-RiderChangeContain.cpp:
    // 269-283) checks for a dead bike before it extends the transport: the
    // rider is destroyed and nothing of `TransportContain::onRemoving` runs,
    // so a dead bike's rider is not scattered. The transport part also waits
    // for the bike's payload to have been created.
    let transport_part = match module_data(list, ctx, container, module) {
        Some(ModuleData::RiderChangeContain(_)) => {
            !list.objects[container].effectively_dead
                && overlord(list, container, module).payload_created
        }
        _ => true,
    };
    if transport_part {
        // TransportContain::onRemoving, which begins with
        // `OpenContain::onRemoving`. HelixContain::onRemoving gives back the
        // regular weapon too.
        open_contain_on_removing(list, ctx, container, rider);
        clear_disabled(list, rider, DISABLED_HELD, ctx);
        if matches!(
            module_data(list, ctx, container, module),
            Some(ModuleData::HelixContain(_))
        ) {
            crate::weapon::set_weapon_bonus_condition(
                list,
                ctx,
                rider,
                WEAPONBONUSCONDITION_GARRISONED,
                false,
            )?;
        }
        if !d.exit_bone.is_empty() {
            let bones = pristine_bone_transforms(list, ctx, container, &d.exit_bone, 0, 1)?;
            if let Some(bone) = bones.first() {
                let transform = object_transform(list, container);
                let world = transform.bone_pos_to_world_retail(bone.translation());
                set_position(list, ctx, rider, world)?;
            }
        }
        if d.orient_like_container_on_exit {
            let angle = list.objects[container].orientation;
            set_orientation(list, ctx, rider, angle)?;
        }
        if d.keep_container_velocity_on_exit {
            take_velocity_of(list, ctx, container, rider, d.exit_pitch_rate);
        }
        let slots = get_transport_slot_count(list, ctx, rider);
        overlord(list, container, module).extra_slots_in_use -= slots - 1;
        // `getObject()->isAboveTerrain()`: `Object::calculateHeightAboveTerrain`
        // measures from the container's layer (reference/ea-Object.cpp:2775-2781),
        // so a transport parked on a bridge is not above it and its riders do
        // not fall (g6-airforce-6ffa: troop crawler 559 on a bridge at 6208).
        if crate::ai::height_above_terrain(list, ctx, container)? > 0.0 {
            if let Some(p) = physics_module(list, ctx, rider) {
                if let ModuleState::Physics(physics) = &mut list.objects[rider].modules[p].state {
                    physics.flags |= ALLOW_TO_FALL;
                }
            }
        }
        let ai = ai_module(list, rider);
        if d.go_aggressive_on_exit {
            if let Some(ai) = ai {
                if let ModuleState::Ai(state) = &mut list.objects[rider].modules[ai].state {
                    state.attitude = ATTITUDE_AGGRESSIVE;
                }
            }
        }
        if list.objects[container].effectively_dead {
            scatter_to_nearby_position(list, ctx, container, rider)?;
        }
        if d.reset_mood_check_time_on_exit {
            // AIUpdateInterface::wakeUpAndAttemptToTarget.
            if let Some(ai) = ai {
                let now = ctx.frame;
                if let ModuleState::Ai(state) = &mut list.objects[rider].modules[ai].state {
                    if state.is_idle() {
                        state.next_mood_check_time = now;
                        state.randomly_offset_mood_check = true;
                    }
                }
            }
        }
        let exit_not_busy = ctx.frame.wrapping_add(d.exit_delay);
        // `TransportContain::onRemoving` writes `m_frameExitNotBusy` for every
        // exit, but a bike's copy holds `m_scuttledOnFrame` instead and
        // `RiderChangeContain::isExitBusy` never reads it; keep the scuttle
        // frame intact while a replacement rider is being taken on.
        if !overlord(list, container, module).containing {
            overlord(list, container, module).frame_exit_not_busy = exit_not_busy;
        }
        if d.armed_riders_upgrade_weapon_set {
            let_riders_upgrade_weapon_set(list, ctx, container, module);
        }
        transfer_combat_bike_weapon_timer(list, ctx, container, rider, false);
    }
    if let Some(ModuleData::RiderChangeContain(rider_change)) =
        module_data(list, ctx, container, module)
    {
        rider_change_on_removing(list, ctx, container, module, rider, rider_change)?;
    }

    on_removed_from(list, ctx, rider);
    Ok(())
}

/// An object leaving another in motion, where both have physics
/// (`TransportContain::onRemoving` and `QueueProductionExitUpdate`): its
/// motive force takes on the other's speed, with a pitch for its center of
/// mass.
pub(crate) fn take_velocity_of(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
    pitch_rate: f32,
) {
    let (Some(parent), Some(child)) = (
        physics_module(list, ctx, container),
        physics_module(list, ctx, rider),
    ) else {
        return;
    };
    let ModuleState::Physics(parent) = &list.objects[container].modules[parent].state else {
        unreachable!("a physics module");
    };
    let velocity = parent.vel;
    let ModuleState::Physics(physics) = &list.objects[rider].modules[child].state else {
        unreachable!("a physics module");
    };
    let (yaw, roll) = (physics.yaw_rate, physics.roll_rate);
    // `child->getMass()`, which adds what the rider itself contains.
    let mass = crate::physics::get_mass(list, ctx, rider);
    let force = velocity.map(|v| v * mass);
    apply_motive_force(list, ctx, rider, child, force);
    let Some(ModuleData::PhysicsBehavior(data)) = module_data(list, ctx, rider, child) else {
        unreachable!("a physics module");
    };
    let pitch = data.center_of_mass_offset * pitch_rate;
    set_pitch_yaw_roll_rates(list, rider, child, [pitch, yaw, roll]);
}

/// `OpenContain::scatterToNearbyPosition`: the rider faces a random way
/// and walks there from the container's center, ignoring the container,
/// or without an AI is put there at once.
fn scatter_to_nearby_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    let angle = ctx.random.real_f32(0.0, std::f32::consts::TAU);
    let min_radius = bounding_circle_radius(&list.objects[container].geometry);
    let max_radius = min_radius + min_radius / 2.0;
    let center = list.objects[container].position;
    let dist = ctx.random.real_f32(min_radius, max_radius);
    let (x, y) = (
        iron_dunes_core::fast_math::x87_mul_ext(
            dist,
            iron_dunes_core::fast_math::x87_sin_cos_ext(angle).1,
        ) + center[0],
        iron_dunes_core::fast_math::x87_mul_ext(
            dist,
            iron_dunes_core::fast_math::x87_sin_cos_ext(angle).0,
        ) + center[1],
    );
    let z = layer_height(list, ctx, x, y, list.objects[container].layer)?;
    set_orientation(list, ctx, rider, angle)?;
    let Some(ai) = ai_module(list, rider) else {
        return set_position(list, ctx, rider, [x, y, z]);
    };
    set_position(list, ctx, rider, center)?;
    let id = list.objects[container].id;
    if let ModuleState::Ai(state) = &mut list.objects[rider].modules[ai].state {
        state.ignore_obstacle = id;
    }
    ai_move_to_position(list, ctx, rider, ai, [x, y, z], CommandSource::Ai)
}

/// `OpenContain::exitObjectViaDoor` for a tunnel, putting out an object
/// it does not hold (a spawn; the tunnel system's riders are not
/// ported). `TunnelContain::removeFromContain` first tells both of the
/// removal even so ([`tunnel_on_removing`]); then the door opens for the
/// door open time, if it has one. With exit paths, the object goes to
/// the art's `ExitStart` bone (several paths, cycled through, are not
/// ported) ([`leave_by_exit_path`]). Without exit paths, the object is only
/// added to the pathfinder's map.
pub(crate) fn exit_tunnel(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    exit: usize,
) -> io::Result<()> {
    let open = match module_data(list, ctx, container, module) {
        Some(ModuleData::TunnelContain(d)) => &d.open,
        Some(ModuleData::CaveContain(d)) => &d.open,
        _ => unreachable!("a TunnelContain or CaveContain module"),
    };
    let (door_open_time, exits) = (open.door_open_time, open.number_of_exit_paths);
    tunnel_on_removing(list, ctx, container, exit)?;
    *door_close_countdown(list, container, module) = door_open_time;
    if door_open_time != 0 {
        let c = &mut list.objects[container].module_conditions;
        *c = (*c & !condition_bit("DOOR_1_CLOSING")) | condition_bit("DOOR_1_OPENING");
    }
    if exits <= 0 {
        add_object_to_pathfind_map(list, ctx, exit);
        return Ok(());
    }
    if exits > 1 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a container's several exit paths are not ported",
        ));
    }
    leave_by_exit_path(list, ctx, container, exit, b"ExitStart", b"ExitEnd")
}

/// `OpenContain::exitObjectInAHurry` of a tunnel or cave, which
/// `TunnelContain` inherits: as [`exit_tunnel`], but the rider leaves by
/// `doQuickExit` ([`leave_in_a_hurry`]).
pub(crate) fn exit_object_in_a_hurry(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    exit: usize,
) -> io::Result<()> {
    let module = (0..list.objects[container].modules.len())
        .find(|&module| {
            matches!(
                module_data(list, ctx, container, module),
                Some(ModuleData::TunnelContain(_) | ModuleData::CaveContain(_))
            )
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                "a hurried exit from a container other than a tunnel is not ported",
            )
        })?;
    let open = match module_data(list, ctx, container, module) {
        Some(ModuleData::TunnelContain(d)) => &d.open,
        Some(ModuleData::CaveContain(d)) => &d.open,
        _ => unreachable!("a TunnelContain or CaveContain module"),
    };
    let (door_open_time, exits) = (open.door_open_time, open.number_of_exit_paths);
    tunnel_on_removing(list, ctx, container, exit)?;
    *door_close_countdown(list, container, module) = door_open_time;
    if door_open_time != 0 {
        let c = &mut list.objects[container].module_conditions;
        *c = (*c & !condition_bit("DOOR_1_CLOSING")) | condition_bit("DOOR_1_OPENING");
    }
    if exits <= 0 {
        add_object_to_pathfind_map(list, ctx, exit);
        return Ok(());
    }
    if exits > 1 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a container's several exit paths are not ported",
        ));
    }
    leave_in_a_hurry(list, ctx, container, exit, b"ExitStart", b"ExitEnd")
}

/// `TunnelContain::removeFromContain`'s events, which it sends before it
/// checks that the tunnel system holds the object:
/// `TunnelContain::onRemoving` (after `OpenContain`'s exit sounds) lets
/// the object go from being held, registers
/// it with the partition if it is not, puts it at the tunnel's position
/// and sets its safe occlusion frame (the drawable is taken to exist);
/// then `Object::onRemovedFrom` clears its masked and unselectable
/// status and its container, and redoes its looks where it is. The
/// controlling player must have a tunnel system (the original dereferences
/// it), and an object the system does not hold is left as it is.
fn tunnel_on_removing(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    object: usize,
) -> io::Result<()> {
    // `OpenContain::onRemoving`: the container's `SoundExit` and the
    // rider's `SoundFallingFromPlane`.
    open_contain_on_removing(list, ctx, container, object);
    // Object::clearDisabled acts on a type disabled at all (NEVER is 0).
    if list.objects[object].disabled_till_frame[DISABLED_HELD] != 0 {
        clear_disabled(list, object, DISABLED_HELD, ctx);
    }
    register_object(list, object);
    let pos = list.objects[container].position;
    set_position(list, ctx, object, pos)?;
    let delay = ctx.things.templates[list.objects[object].template].occlusion_delay;
    list.objects[object].safe_occlusion_frame = ctx.frame.wrapping_add(delay);
    // `doUnloadSound`, which ends `TunnelContain::onRemoving`.
    if let Some(module) = tunnel_contain_module(list, ctx, container) {
        open_contain_load_sound(list, ctx, container, module, false, true);
    }
    let o = &mut list.objects[object];
    o.status &= !(OBJECT_STATUS_MASKED | OBJECT_STATUS_UNSELECTABLE);
    o.contained_by = None;
    o.contained_by_frame = 0;
    handle_partition_cell_maintenance(list, ctx, object);
    let Some(tunnels) = tunnel_system_mut(list, ctx, container) else {
        // A null owning player is game teardown in the original, which
        // returns after the removal events above.
        return Ok(());
    };
    if !tunnels.contained.contains(&object) {
        return Ok(());
    }
    tunnels.contained.retain(|&rider| rider != object);
    // CaveContain::onRemoving, with no one left: back to the original team.
    let empty = tunnels.contained.is_empty();
    if empty {
        if let Some(cave) = cave_state(list, container) {
            let original = cave.original_team;
            change_team_on_all_connected_caves(list, ctx, container, original, false)?;
        }
    }
    Ok(())
}

/// `MAX_GARRISON_POINTS`.
const MAX_GARRISON_POINTS: usize = 40;

/// `GarrisonPointData`, without its gun barrel drawable: who stands at the
/// point, at what it fires and since when.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GarrisonPoint {
    pub object: crate::object::ObjectId,
    pub target: crate::object::ObjectId,
    pub place_frame: u32,
}

/// `m_garrisonPoint`, `m_garrisonPointData` and `m_garrisonPointsInUse`,
/// once loaded: the points for pristine, damaged and really damaged.
#[derive(Debug, Clone, PartialEq)]
pub struct GarrisonPoints {
    pub positions: [Vec<[f32; 3]>; 3],
    pub data: Vec<Option<GarrisonPoint>>,
    pub in_use: usize,
}

/// `GarrisonContain::loadGarrisonPoints`: every point at the building's
/// position, then its `FIREPOINT` bones as the garrisoned building has them
/// pristine, damaged and really damaged. The drawable's flags are switched in
/// turn and only restored at the end, so each switch keeps what the last one
/// set: the damaged and really damaged lookups are garrisoned too. The
/// switches stand in for the body's own damage condition, whatever it is.
fn load_garrison_points(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
) -> io::Result<()> {
    let center = list.objects[container].position;
    let transform = object_transform(list, container);
    let bits = |names: &[&str]| names.iter().fold(0u128, |c, n| c | condition_bit(n));
    let steps = [
        (
            bits(&["REALLYDAMAGED", "RUBBLE", "SPECIAL_DAMAGED", "DAMAGED"]),
            bits(&["GARRISONED"]),
        ),
        (
            bits(&["REALLYDAMAGED", "RUBBLE", "SPECIAL_DAMAGED"]),
            bits(&["DAMAGED"]),
        ),
        (
            bits(&["RUBBLE", "SPECIAL_DAMAGED", "DAMAGED"]),
            bits(&["REALLYDAMAGED"]),
        ),
    ];
    let mut condition = crate::art::model_condition(list, ctx, container)?;
    let mut positions: [Vec<[f32; 3]>; 3] = Default::default();
    for (index, (clear, set)) in steps.into_iter().enumerate() {
        condition = (condition & !clear) | set;
        let bones = crate::art::pristine_bone_transforms_for_condition(
            list,
            ctx,
            container,
            condition,
            b"FIREPOINT",
            1,
            MAX_GARRISON_POINTS,
        )?;
        let mut points = vec![center; MAX_GARRISON_POINTS];
        for (point, bone) in points.iter_mut().zip(bones.iter()) {
            *point = transform.bone_pos_to_world_retail(bone.translation());
        }
        positions[index] = points;
    }
    garrison(list, container, module).points = Some(Box::new(GarrisonPoints {
        positions,
        data: vec![None; MAX_GARRISON_POINTS],
        in_use: 0,
    }));
    Ok(())
}

fn points(list: &mut ObjectList, container: usize, module: usize) -> &mut GarrisonPoints {
    garrison(list, container, module)
        .points
        .as_deref_mut()
        .expect("loaded garrison points")
}

/// `findConditionIndex`: by the building's damage.
fn find_condition_index(list: &ObjectList, container: usize) -> usize {
    match crate::body::damage_state(list, container) {
        0 => 0,
        1 => 1,
        _ => 2,
    }
}

/// `findClosestFreeGarrisonPointIndex`.
fn find_closest_free_point(
    p: &GarrisonPoints,
    condition: usize,
    target: [f32; 3],
) -> Option<usize> {
    if p.in_use == MAX_GARRISON_POINTS {
        return None;
    }
    let mut closest: Option<(usize, f32)> = None;
    for i in 0..MAX_GARRISON_POINTS {
        if p.data[i].is_none() {
            let d = dist_sqr_3d(target, p.positions[condition][i]);
            if closest.is_none_or(|(_, best)| d < best) {
                closest = Some((i, d));
            }
        }
    }
    closest.map(|(i, _)| i)
}

/// `GarrisonContain::calcBestGarrisonPosition` of an enclosing garrison: the
/// free point, for the building's damage, closest to the target. Points not
/// yet loaded are all at the origin, as the constructor zeroes them.
pub(crate) fn calc_best_garrison_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    target: [f32; 3],
) -> Option<[f32; 3]> {
    let (module, _) = garrison_module(list, ctx, container)?;
    let ModuleState::Garrison(state) = &list.objects[container].modules[module].state else {
        return None;
    };
    let condition = find_condition_index(list, container);
    match state.points.as_deref() {
        Some(p) => find_closest_free_point(p, condition, target).map(|i| p.positions[condition][i]),
        None => Some([0.0; 3]),
    }
}

/// `AIUpdateInterface::getCurrentVictimPos`: while attacking with no
/// victim recorded (a position, or an object attack not yet updated), the
/// machine's goal position.
fn current_victim_pos(list: &ObjectList, rider: usize, ai: usize) -> Option<[f32; 3]> {
    if list.objects[rider].status & status_bit!("IS_ATTACKING") == 0 {
        return None;
    }
    let state = crate::ai::ai(list, rider, ai);
    if state.current_victim != crate::object::INVALID_ID {
        return None;
    }
    Some(state.machine.as_ref().map_or([0.0; 3], |m| m.goal_position))
}

/// `GarrisonContain.cpp`'s `calcDistSqr`. The compiled sum adds the z and y
/// squares first and the x square last (`calcDistSqr` at 0x664770 and its
/// inlined copies in the or16 build), unlike the source's x + y + z.
fn dist_sqr_3d(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d[2] * d[2] + d[1] * d[1]) + d[0] * d[0]
}

/// `getObjectGarrisonPointIndex`.
fn point_index_of(
    list: &mut ObjectList,
    container: usize,
    module: usize,
    rider: usize,
) -> Option<usize> {
    let id = list.objects[rider].id;
    points(list, container, module)
        .data
        .iter()
        .position(|d| d.is_some_and(|d| d.object == id))
}

/// `putObjectAtGarrisonPoint`, without its gun barrel.
#[allow(clippy::too_many_arguments)]
fn put_at_point(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
    target: crate::object::ObjectId,
    condition: usize,
    index: usize,
) -> io::Result<()> {
    let p = points(list, container, module);
    if p.data[index].is_some() {
        return Ok(());
    }
    let pos = p.positions[condition][index];
    set_position(list, ctx, rider, pos)?;
    let object = list.objects[rider].id;
    let p = points(list, container, module);
    p.data[index] = Some(GarrisonPoint {
        object,
        target,
        place_frame: ctx.frame,
    });
    p.in_use += 1;
    Ok(())
}

/// `putObjectAtBestGarrisonPoint`: unless already at one, at the free point
/// nearest the target.
fn put_at_best_point(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
    target: Option<usize>,
    target_pos: [f32; 3],
) -> io::Result<()> {
    let target_pos = target.map_or(target_pos, |t| list.objects[t].position);
    if point_index_of(list, container, module, rider).is_some() {
        return Ok(());
    }
    let condition = find_condition_index(list, container);
    let Some(index) =
        find_closest_free_point(points(list, container, module), condition, target_pos)
    else {
        return Ok(());
    };
    let id = target.map_or(crate::object::INVALID_ID, |t| list.objects[t].id);
    put_at_point(list, ctx, container, module, rider, id, condition, index)
}

/// `removeObjectFromGarrisonPoint`, searching if no index is given: back to
/// the building's center.
fn remove_from_point(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
    index: Option<usize>,
) -> io::Result<()> {
    if garrison(list, container, module).points.is_none() {
        return Ok(());
    }
    let index = index.or_else(|| point_index_of(list, container, module, rider));
    let Some(index) = index else {
        return Ok(());
    };
    let p = points(list, container, module);
    p.data[index] = None;
    p.in_use -= 1;
    let center = list.objects[container].position;
    set_position(list, ctx, rider, center)
}

/// `GarrisonContain::attemptBestFirePointPosition`: off its point, to the
/// best one for the target (an object or a position), and kept there only
/// if in range.
fn attempt_best_fire_point(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
    target: Option<usize>,
    target_pos: [f32; 3],
    in_range: impl Fn(&ObjectList) -> io::Result<bool>,
) -> io::Result<bool> {
    let Some((module, _)) = garrison_module(list, ctx, container) else {
        return Ok(false);
    };
    if garrison(list, container, module).points.is_none() {
        load_garrison_points(list, ctx, container, module)?;
    }
    remove_from_point(list, ctx, container, module, rider, None)?;
    put_at_best_point(list, ctx, container, module, rider, target, target_pos)?;
    if in_range(list)? {
        return Ok(true);
    }
    remove_from_point(list, ctx, container, module, rider, None)?;
    Ok(false)
}

/// `GarrisonContain::attemptBestFirePointPosition` at a victim: off its point,
/// to the best one for the victim, and kept there only if in range.
pub(crate) fn attempt_best_fire_point_position(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
    victim: usize,
    in_range: impl Fn(&ObjectList) -> io::Result<bool>,
) -> io::Result<bool> {
    attempt_best_fire_point(
        list,
        ctx,
        container,
        rider,
        Some(victim),
        [0.0; 3],
        in_range,
    )
}

/// `GarrisonContain::attemptBestFirePointPosition` at a position: off its
/// point, to the best one for the position, and kept there only if in range.
pub(crate) fn attempt_best_fire_point_position_at(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
    target_pos: [f32; 3],
    in_range: impl Fn(&ObjectList) -> io::Result<bool>,
) -> io::Result<bool> {
    attempt_best_fire_point(list, ctx, container, rider, None, target_pos, in_range)
}

fn garrison_module<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    container: usize,
) -> Option<(usize, &'a GarrisonContainModuleData)> {
    (0..list.objects[container].modules.len()).find_map(|m| {
        match module_data(list, ctx, container, m) {
            Some(ModuleData::GarrisonContain(d)) => Some((m, d)),
            _ => None,
        }
    })
}

fn heal_module<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    container: usize,
) -> Option<(usize, &'a HealContainModuleData)> {
    (0..list.objects[container].modules.len()).find_map(|m| {
        match module_data(list, ctx, container, m) {
            Some(ModuleData::HealContain(d)) => Some((m, d)),
            _ => None,
        }
    })
}

/// `matchObjectsToGarrisonPoints` of an enclosing garrison: riders no longer
/// attacking, or whose goal is out of range, leave their points; riders with
/// victims take the best free ones; and those at points move to closer ones
/// as they free up (`trackTargets`; the gun barrels are the client's).
fn match_objects_to_garrison_points(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
) -> io::Result<()> {
    // The points are loaded once someone is inside; until then there is
    // nothing to match.
    if garrison(list, container, module).points.is_none() {
        if garrison(list, container, module)
            .contain
            .contained
            .is_empty()
        {
            return Ok(());
        }
        load_garrison_points(list, ctx, container, module)?;
    }
    // removeInvalidObjectsFromGarrisonPoints.
    if points(list, container, module).in_use != 0 {
        for i in 0..MAX_GARRISON_POINTS {
            let Some(point) = points(list, container, module).data[i] else {
                continue;
            };
            let Some(rider) = list.find(point.object) else {
                continue;
            };
            let mut valid = true;
            if let Some(ai) = crate::pathfind::ai_module(list, rider) {
                // `ai->getGoalObject()`: an attack keeps its victim in the
                // port's attack state, not on the machine.
                let goal = crate::ai::attack::goal_object(list, rider, ai);
                if let Some(goal) = list.find(goal) {
                    valid = match crate::ai::attack::current_weapon_template(list, ctx, rider) {
                        Some(weapon) => {
                            crate::ai::mood::within_attack_range(list, ctx, rider, goal, weapon)?
                        }
                        None => false,
                    };
                }
            }
            let attacking = list.objects[rider].status & status_bit!("IS_ATTACKING") != 0;
            if !attacking || !valid {
                remove_from_point(list, ctx, container, module, rider, Some(i))?;
            }
        }
    }
    // addValidObjectsToGarrisonPoints: at the victim, or else at the
    // victim's position.
    let riders = garrison(list, container, module).contain.contained.clone();
    for &rider in &riders {
        if let Some(ai) = crate::pathfind::ai_module(list, rider) {
            if let Some(victim) = list.find(crate::ai::ai(list, rider, ai).current_victim) {
                put_at_best_point(list, ctx, container, module, rider, Some(victim), [0.0; 3])?;
            } else if let Some(pos) = current_victim_pos(list, rider, ai) {
                put_at_best_point(list, ctx, container, module, rider, None, pos)?;
            }
        }
    }
    // trackTargets.
    let condition = find_condition_index(list, container);
    for &rider in &riders {
        let Some(ours) = point_index_of(list, container, module, rider) else {
            continue;
        };
        let Some(ai) = crate::pathfind::ai_module(list, rider) else {
            continue;
        };
        let victim = list.find(crate::ai::ai(list, rider, ai).current_victim);
        let victim_pos = match victim {
            Some(victim) => list.objects[victim].position,
            None => match current_victim_pos(list, rider, ai) {
                Some(pos) => pos,
                None => continue,
            },
        };
        let our_pos = list.objects[rider].position;
        let p = points(list, container, module);
        if let Some(new) = find_closest_free_point(p, condition, victim_pos) {
            if dist_sqr_3d(victim_pos, p.positions[condition][new])
                < dist_sqr_3d(victim_pos, our_pos)
            {
                remove_from_point(list, ctx, container, module, rider, Some(ours))?;
                let id = victim.map_or(crate::object::INVALID_ID, |v| list.objects[v].id);
                put_at_point(list, ctx, container, module, rider, id, condition, new)?;
            }
        }
    }
    Ok(())
}
