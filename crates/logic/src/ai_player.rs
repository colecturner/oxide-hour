// Based on EA's AIPlayer.cpp, AISkirmishPlayer.cpp, Player.cpp,
// PlayerList.cpp, ProductionPrerequisite.cpp and BuildAssistant.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The computer players' `AIPlayer`: what `PlayerList::newMap` does with
//! their build lists, and `PlayerList::update`'s timers. Work orders are
//! not kept: what would first queue one is an error, so no order can be
//! waiting for a unit that is produced.
use crate::ai::moving::ai_move_to_position_even_if_sleeping;
use crate::collide::{geom_collides_with_geom, CollideInfo};
use crate::contain::is_equivalent_to;
use crate::destroy::destroy_object;
use crate::game_logic::is_kind_of;
use crate::minefield::bounding_circle_radius;
use crate::module::{CommandSource, ModuleState};
use crate::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::{self, handle_partition_cell_maintenance};
use crate::pathfind::{add_object_to_pathfind_map, ai_module, remove_object_from_pathfind_map};
use crate::physics::bounding_sphere_radius;
use crate::player::{AiKind, Relationship};
use crate::production::{production, production_module, queue_create_unit};
use crate::properties::update_obj_values_from_map_properties;
use crate::terrain::ground_height;
use crate::upgrade::{controlling_player, module_data, on_build_complete, update_upgrade_modules};
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NAMEKEY_INVALID;
use iron_dunes_data::command::GUI_COMMAND_NAMES;
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::thing::{GeometryInfo, BUILDABLE_STATUS_NAMES, GEOMETRY_NAMES};
use iron_dunes_map::sides::BuildListInfo;
use std::io;

/// `OBJECT_STATUS_RECONSTRUCTING`.
const OBJECT_STATUS_RECONSTRUCTING: u128 = 1 << 21;

/// `OBJECT_STATUS_SOLD`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;

/// `LOGICFRAMES_PER_SECOND`.
const LOGICFRAMES_PER_SECOND: i32 = 30;

/// `BuildListInfo::UNLIMITED_REBUILDS`, as `getNumRebuilds` returns it.
const UNLIMITED_REBUILDS: i32 = -1;

const PI: f32 = std::f32::consts::PI;

fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

/// An `AIPlayer` (or `AISkirmishPlayer`): what its constructor sets and
/// its update reads.
#[derive(Debug, Clone, PartialEq)]
pub struct AiPlayer {
    pub kind: AiKind,
    pub build_delay: i32,
    pub team_delay: i32,
    pub team_timer: i32,
    pub structure_timer: i32,
    pub ready_to_build_team: bool,
    pub ready_to_build_structure: bool,
    pub base_center: [f32; 2],
    pub base_radius: f32,
    pub base_center_set: bool,
    /// `m_teamBuildQueue`, from its head.
    pub team_build_queue: Vec<TeamInQueue>,
}

/// `WorkOrder`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorkOrder {
    pub thing: usize,
    /// `m_factoryID`.
    pub factory: ObjectId,
    pub num_required: i32,
    pub num_completed: i32,
    pub required: bool,
    pub is_resource_gatherer: bool,
}

/// `TeamInQueue`, its team an index into the team factory's teams.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TeamInQueue {
    pub work_orders: Vec<WorkOrder>,
    pub priority_build: bool,
    pub frame_started: u32,
    pub team: usize,
}

impl AiPlayer {
    /// The constructor: neither teams nor structures start until frame 1.
    pub fn new(kind: AiKind) -> Self {
        Self {
            kind,
            build_delay: 0,
            team_delay: 0,
            team_timer: 2,
            structure_timer: 2,
            ready_to_build_team: false,
            ready_to_build_structure: false,
            base_center: [0.0; 2],
            base_radius: 0.0,
            base_center_set: false,
            team_build_queue: Vec::new(),
        }
    }
}

fn ai_player<'a>(ctx: &'a mut NewObjectContext<'_>, player: usize) -> &'a mut AiPlayer {
    ctx.players.players[player]
        .ai
        .as_mut()
        .expect("a computer player")
}

/// `Player::getAiBaseCenter`: a player with an AI whose base has a center.
pub(crate) fn base_center(ctx: &NewObjectContext<'_>, player: usize) -> Option<[f32; 2]> {
    let ai = ctx.players.players[player].ai.as_ref()?;
    ai.base_center_set.then_some(ai.base_center)
}

/// `ProductionUpdate`'s `getProductionUpdateInterface`.
fn produces(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    production_module(list, ctx, object).is_some()
}

/// `PlayerList::newMap`, which ends `startNewGame`: each computer
/// player's `AIPlayer::newMap`.
pub fn new_map(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> io::Result<()> {
    for player in 0..ctx.players.players.len() {
        if ctx.players.players[player].ai.is_some() {
            new_map_for(list, ctx, player)?;
        }
    }
    Ok(())
}

/// `AIPlayer::newMap`: the factories the player has are put at the head
/// of its build list as they are found, with no rebuilds; the base's
/// center and radius are taken from the list; then each entry the list
/// had before (those it starts from) is built now if initially built,
/// or else gains a rebuild, as its first build uses one.
fn new_map_for(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<()> {
    let mut factories = 0;
    for object in (0..list.objects.len()).rev() {
        if controlling_player(list, ctx, object) != player || !produces(list, ctx, object) {
            continue;
        }
        let o = &list.objects[object];
        let info = BuildListInfo {
            template_name: ctx.things.templates[o.template].name.clone(),
            location: o.position,
            angle: o.orientation,
            object_id: o.id,
            ..BuildListInfo::default()
        };
        ctx.players.players[player].build_list.insert(0, info);
        factories += 1;
    }
    compute_center_and_radius_of_base(ctx, player);
    for index in factories..ctx.players.players[player].build_list.len() {
        let info = &ctx.players.players[player].build_list[index];
        if info.template_name.is_empty() || ctx.things.find_index(&info.template_name).is_none() {
            continue;
        }
        let info = &ctx.players.players[player].build_list[index];
        if info.is_initially_built {
            let plan = ctx
                .things
                .find_index(&info.template_name)
                .expect("found above");
            build_structure_now(list, ctx, player, plan, index)?;
            continue;
        }
        let info = &mut ctx.players.players[player].build_list[index];
        if info.num_rebuilds != UNLIMITED_REBUILDS {
            info.num_rebuilds += 1;
        }
    }
    Ok(())
}

/// `AIPlayer::buildStructureNow`: the structure is made out of thin air
/// (`buildObjectNow`), given the entry's name, health and unsellability
/// as map properties, and finished: not under construction, its upgrades
/// update, and a supply center's entry wants gatherers. The script the
/// entry attaches does not run (scripts are not ported), and its rally
/// point stays as it is: the original never applies the entry's offset.
fn build_structure_now(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    plan: usize,
    index: usize,
) -> io::Result<()> {
    let info = &ctx.players.players[player].build_list[index];
    let (location, angle) = (info.location, info.angle);
    let mut properties = Dict::default();
    let values = [
        (
            &b"objectName"[..],
            DictValue::AsciiString(info.building_name.clone()),
        ),
        (
            b"objectScriptAttachment",
            DictValue::AsciiString(info.script.clone()),
        ),
        (b"objectInitialHealth", DictValue::Int(info.health)),
        (b"objectUnsellable", DictValue::Bool(info.unsellable)),
    ];
    for (key, value) in values {
        properties.set(ctx.name_keys.name_to_key(key), value);
    }
    let made = build_object_now(list, ctx, player, plan, location, angle)?;
    update_obj_values_from_map_properties(list, made, &properties, ctx)?;
    let id = list.objects[made].id;
    let frame = ctx.frame;
    let info = &mut ctx.players.players[player].build_list[index];
    info.object_id = id;
    info.object_timestamp = frame + 1;
    list.objects[made].status &= !(OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_RECONSTRUCTING);
    update_upgrade_modules(list, made, ctx)?;
    check_for_supply_center(list, ctx, player, index, made);
    Ok(())
}

/// `AIPlayer::checkForSupplyCenter`: a building with a
/// `SupplyCenterDockUpdate` wants the gatherers its side's `AIData` gives
/// for the difficulty (the script engine's global one, normal unless
/// the game chose otherwise, which is not ported), and one more that
/// comes with it, from none yet (-1).
fn check_for_supply_center(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    index: usize,
    made: usize,
) {
    let center = (0..list.objects[made].modules.len()).any(|m| {
        matches!(
            module_data(list, ctx, made, m),
            Some(ModuleData::SupplyCenterDockUpdate(_))
        )
    });
    if !center {
        return;
    }
    let side = &ctx.players.players[player].side;
    let desired = ctx.ai_data.side_info(side).map_or(0, |info| info.normal);
    let info = &mut ctx.players.players[player].build_list[index];
    info.is_supply_building = true;
    info.current_gatherers = -1;
    info.desired_gatherers = desired + 1;
}

/// `BuildAssistant::buildObjectNow` with no constructor object: what the
/// site can clear is cleared, and what it can move moves (a computer
/// player builds whether or not they do). The object is made on the
/// player's default team, under construction if a structure, and placed
/// on the ground. Its pathfinding footprint is made twice over as the
/// player hears of it (`onStructureConstructionComplete`, whose score and
/// power are not kept and whose speech is the client's), and with the
/// AI's delays restarted (`onStructureProduced`, finding no entry yet for
/// the object, nor a rebuild hole making it). Its create modules are told
/// it is built, and it looks at once.
fn build_object_now(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    plan: usize,
    location: [f32; 3],
    angle: f32,
) -> io::Result<usize> {
    clear_removable_for_construction(list, ctx, plan, location, angle)?;
    move_objects_for_construction(list, ctx, player, plan, location, angle)?;
    let thing = &ctx.things.templates[plan];
    let structure = is_kind_of(thing, "STRUCTURE");
    let status = if structure {
        OBJECT_STATUS_UNDER_CONSTRUCTION
    } else {
        0
    };
    let team = ctx.players.players[player].default_team;
    let made = new_object(list, ctx, plan, team, status)?;
    let ground = [
        location[0],
        location[1],
        ground_height(ctx.terrain, location[0], location[1]),
    ];
    set_position(list, ctx, made, ground)?;
    set_orientation(list, ctx, made, angle)?;
    add_object_to_pathfind_map(list, ctx, made);
    if structure {
        remove_object_from_pathfind_map(list, ctx, made)?;
        add_object_to_pathfind_map(list, ctx, made);
        let ai = ai_player(ctx, player);
        ai.team_delay = 0;
        ai.build_delay = 0;
    } else {
        return Err(unsupported(
            "an AI player's build list making a unit is not ported",
        ));
    }
    on_build_complete(list, made, ctx)?;
    handle_partition_cell_maintenance(list, ctx, made);
    Ok(made)
}

/// `PartitionManager::iteratePotentialCollisions`, in three dimensions:
/// the objects the geometry there would collide with, within its bounding
/// sphere and a little more.
fn potential_collisions(
    list: &ObjectList,
    geometry: GeometryInfo,
    position: [f32; 3],
    angle: f32,
) -> io::Result<Vec<usize>> {
    let this = CollideInfo {
        position,
        geom: geometry,
        angle,
    };
    partition::objects_in_range_of_position_3d(
        list,
        position,
        bounding_sphere_radius(&geometry) * 1.1,
        |other| {
            let o = &list.objects[other];
            Ok(geom_collides_with_geom(
                &this,
                &CollideInfo {
                    position: o.position,
                    geom: o.geometry,
                    angle: o.orientation,
                },
            ))
        },
    )
}

/// `BuildAssistant::isRemovableForConstruction`.
fn is_removable_for_construction(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> bool {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    is_kind_of(thing, "SHRUBBERY") || is_kind_of(thing, "CLEARED_BY_BUILD") || o.effectively_dead
}

/// `BuildAssistant::clearRemovableForConstruction`: what is removable on
/// the site and not always selectable would be destroyed, which is not
/// ported. The terrain's trees and props it also removes are the client's.
fn clear_removable_for_construction(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    plan: usize,
    location: [f32; 3],
    angle: f32,
) -> io::Result<()> {
    let geometry = ctx.things.templates[plan].geometry;
    for them in potential_collisions(list, geometry, location, angle)? {
        let thing = &ctx.things.templates[list.objects[them].template];
        if is_removable_for_construction(list, ctx, them) && !is_kind_of(thing, "ALWAYS_SELECTABLE")
        {
            destroy_object(list, ctx, them)?;
        }
    }
    Ok(())
}

/// `BuildAssistant::moveObjectsForConstruction`, over a box the size of
/// the structure (its own geometry if a box). Mines and inert things
/// stay, and neither what was cleared nor what is always selectable
/// counts. A neutral or allied object with an AI is sent to a random
/// place around the site, between half and one and a half times the
/// fudged distance to the box's corner, even if asleep; the others cannot
/// move, which a computer player ignores.
fn move_objects_for_construction(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    plan: usize,
    location: [f32; 3],
    angle: f32,
) -> io::Result<()> {
    let own = ctx.things.templates[plan].geometry;
    let geometry = if GEOMETRY_NAMES[own.geometry_type] == "BOX" {
        own
    } else {
        GeometryInfo {
            geometry_type: GEOMETRY_NAMES
                .iter()
                .position(|n| *n == "BOX")
                .expect("a box"),
            is_small: false,
            height: 10.0,
            major_radius: own.major_radius,
            minor_radius: own.major_radius,
        }
    };
    let radius = (f64::from(geometry.major_radius).powi(2)
        + f64::from(geometry.minor_radius).powi(2))
    .sqrt() as f32
        * 1.4;
    for them in potential_collisions(list, geometry, location, angle)? {
        let thing = &ctx.things.templates[list.objects[them].template];
        if is_kind_of(thing, "MINE")
            || is_kind_of(thing, "INERT")
            || is_kind_of(thing, "ALWAYS_SELECTABLE")
            || is_removable_for_construction(list, ctx, them)
        {
            continue;
        }
        let owner = controlling_player(list, ctx, them);
        let relation = ctx.players.players[player]
            .relations
            .get(&owner)
            .copied()
            .unwrap_or(Relationship::Neutral);
        if relation == Relationship::Enemies {
            continue;
        }
        if let Some(module) = ai_module(list, them) {
            let varied_radius = ctx.random.real_f32(0.5, 1.5) * radius;
            let dir = ctx.random.real_f32(-PI, PI);
            let destination = [
                location[0] + dir.cos() * varied_radius,
                location[1] + dir.sin() * varied_radius,
                location[2],
            ];
            ai_move_to_position_even_if_sleeping(
                list,
                ctx,
                them,
                module,
                destination,
                CommandSource::Ai,
            )?;
        }
    }
    Ok(())
}

/// `AIPlayer::computeCenterAndRadiusOfBase`: the entries' average place,
/// and the farthest entry from it, each entry's axes widened by 0.4 of
/// its template's bounding circle.
fn compute_center_and_radius_of_base(ctx: &mut NewObjectContext<'_>, player: usize) {
    let entries: Vec<([f32; 3], f32)> = ctx.players.players[player]
        .build_list
        .iter()
        .filter(|info| !info.template_name.is_empty())
        .filter_map(|info| {
            let plan = ctx.things.find(&info.template_name)?;
            Some((info.location, bounding_circle_radius(&plan.geometry)))
        })
        .collect();
    let mut total = [0.0f32; 2];
    for (location, _) in &entries {
        total[0] += location[0];
        total[1] += location[1];
    }
    if !entries.is_empty() {
        total[0] /= entries.len() as f32;
        total[1] /= entries.len() as f32;
    }
    let mut max_radius_sqr = 0.0f32;
    for (location, radius) in &entries {
        let dx = (location[0] - total[0]).abs() + radius * 0.4;
        let dy = (location[1] - total[1]).abs() + radius * 0.4;
        max_radius_sqr = max_radius_sqr.max(dx * dx + dy * dy);
    }
    let ai = ai_player(ctx, player);
    ai.base_center_set = !entries.is_empty();
    ai.base_center = total;
    ai.base_radius = max_radius_sqr.sqrt();
}

/// `PlayerList::update`, as `AI::update` runs it: each computer player's
/// `AIPlayer::update`. A player's teams' generic scripts, the power
/// sabotage timer and the academy stats it then updates are not ported
/// (no team runs a generic script yet, nor is any power sabotaged).
pub(crate) fn update_players(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    for player in 0..ctx.players.players.len() {
        if ctx.players.players[player].ai.is_some() {
            update(list, ctx, player)?;
        }
    }
    Ok(())
}

/// `AIPlayer::update`. No queued team is ever ready, so the ready queue
/// is empty ([`check_queued_teams`]); no structure is queued for repair,
/// so bridges wait; and with its timers before frame 2, the upgrades and skills
/// wait (later they are an error).
fn update(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, player: usize) -> io::Result<()> {
    do_base_building(list, ctx, player)?;
    check_queued_teams(ctx, player)?;
    do_team_building(ctx, player)?;
    if ctx.frame >= 2 && ctx.players.players[player].science_purchase_points > 0 {
        return Err(unsupported(
            "an AI player purchasing sciences is not ported",
        ));
    }
    Ok(())
}

/// `AIPlayer::checkQueuedTeams`: a team out of time, a team built and a
/// team (one with an idle member, here any) that runs a script as it is
/// made are not ported, nor is finishing a unit, so none is built.
fn check_queued_teams(ctx: &NewObjectContext<'_>, player: usize) -> io::Result<()> {
    let queue = ctx.players.players[player]
        .ai
        .as_ref()
        .map_or(&[][..], |ai| &ai.team_build_queue[..]);
    for team in queue {
        let proto = ctx.teams.teams[team.team].prototype;
        let template = &ctx.teams.prototypes[proto].template;
        if template.execute_actions
            || (template.initial_idle_frames >= 1
                && i64::from(ctx.frame)
                    > i64::from(team.frame_started) + i64::from(template.initial_idle_frames))
        {
            return Err(unsupported(
                "a queued team running out of time or running its script is not ported",
            ));
        }
    }
    Ok(())
}

/// `AIPlayer::doBaseBuilding`: the structure timer runs down until ready,
/// and every two seconds a ready player processes its build list.
fn do_base_building(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<()> {
    if !ctx.players.players[player].can_build_base {
        return Ok(());
    }
    let ai = ai_player(ctx, player);
    if !ai.ready_to_build_structure {
        ai.structure_timer -= 1;
        if ai.structure_timer <= 0 {
            ai.ready_to_build_structure = true;
            ai.build_delay = 0;
        }
    }
    ai.build_delay -= 1;
    if ai.build_delay < 1 {
        if ai.ready_to_build_structure {
            process_base_building(list, ctx, player)?;
        }
        let ai = ai_player(ctx, player);
        if ai.build_delay < 1 {
            ai.build_delay = 2 * LOGICFRAMES_PER_SECOND;
        }
    }
    Ok(())
}

/// `AIPlayer::processBaseBuilding`, as ready to build: entries that are
/// not on the map and have rebuilds left are built with a dozer, one per
/// pass. An entry's object lost or captured is not ported.
fn process_base_building(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<()> {
    for index in 0..ctx.players.players[player].build_list.len() {
        let info = &ctx.players.players[player].build_list[index];
        if info.template_name.is_empty() {
            continue;
        }
        let Some(plan) = ctx.things.find_index(&info.template_name) else {
            continue;
        };
        let location = info.location;
        let buildable = info.num_rebuilds > 0 || info.num_rebuilds == UNLIMITED_REBUILDS;
        let id = info.object_id;
        if id != INVALID_ID {
            let Some(object) = list.find(id) else {
                return Err(unsupported(
                    "an AI player's build list object being gone is not ported",
                ));
            };
            if controlling_player(list, ctx, object) != player {
                return Err(unsupported(
                    "an AI player's build list object being captured is not ported",
                ));
            }
            if list.objects[object].status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
                return Err(unsupported(
                    "an AI player resuming construction is not ported",
                ));
            }
        } else if info.object_timestamp > 0 {
            return Err(unsupported("an AI player waiting to rebuild is not ported"));
        }
        if buildable
            && id == INVALID_ID
            && build_structure_with_dozer(list, ctx, player, plan, location)?
        {
            break;
        }
    }
    Ok(())
}

/// `AIPlayer::buildStructureWithDozer`, as far as finding the dozer and
/// the money: nothing is built without them. Placing the structure is
/// not ported.
fn build_structure_with_dozer(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    plan: usize,
    location: [f32; 3],
) -> io::Result<bool> {
    if find_dozer(list, ctx, player, location)?.is_none() {
        return Ok(false);
    }
    if i64::from(ctx.players.players[player].money)
        < i64::from(calc_cost_to_build(ctx, player, plan))
    {
        return Ok(false);
    }
    Err(unsupported(
        "an AI player's dozer placing a structure is not ported",
    ))
}

/// `ThingTemplate::calcCostToBuild`, truncated from the product of its
/// floats.
pub(crate) fn calc_cost_to_build(
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    plan: usize,
) -> i32 {
    let thing = &ctx.things.templates[plan];
    let name_key = ctx.name_keys.name_to_key(&thing.name);
    let p = &ctx.players.players[player];
    let change = p
        .production_cost_changes
        .get(&name_key)
        .copied()
        .unwrap_or(0.0);
    let mut modifier = 1.0 + change;
    for c in &p.kind_of_production_cost_changes {
        if thing.kind_of & c.kind_of != 0 {
            modifier *= 1.0 + c.percent;
        }
    }
    let handicap = p.handicap[0][usize::from(is_kind_of(thing, "STRUCTURE"))];
    (f32::from(thing.build_cost) * modifier * handicap) as i32
}

/// `AIPlayer::findDozer`: of the player's dozers (with a dozer AI), an
/// idle one closest to the place, in the object list's order. All of
/// them are idle (their tasks are not ported), and no worker is ferrying
/// supplies until it docks (not ported) or is forced to want them (an
/// error when it updates). With no dozer at all, the player queues one.
fn find_dozer(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    location: [f32; 3],
) -> io::Result<Option<usize>> {
    let mut closest: Option<(usize, f32)> = None;
    let mut need_dozer = true;
    for object in (0..list.objects.len()).rev() {
        if !list.is_live(object)
            || controlling_player(list, ctx, object) != player
            || !is_kind_of(
                &ctx.things.templates[list.objects[object].template],
                "DOZER",
            )
        {
            continue;
        }
        let Some(ai) = ai_module(list, object) else {
            continue;
        };
        let ModuleState::Ai(state) = &list.objects[object].modules[ai].state else {
            continue;
        };
        if state.dozer.is_none() {
            continue;
        }
        if state.supply_truck.is_some() && state.force_wanting {
            continue;
        }
        need_dozer = false;
        let at = list.objects[object].position;
        let (dx, dy) = (location[0] - at[0], location[1] - at[1]);
        let distance = dx * dx + dy * dy;
        if closest.is_none_or(|(_, best)| distance < best) {
            closest = Some((object, distance));
        }
    }
    if need_dozer {
        queue_dozer(list, ctx, player)?;
    }
    Ok(closest.map(|(object, _)| object))
}

/// `AIPlayer::queueDozer`: unless a dozer is in the queue, with units
/// allowed for the moment, the newest template of a dozer some factory on
/// the list can make goes at the head of the queue, for the default team,
/// and the team delay restarts. The order holds no factory unless the
/// factory can start it now (it might lack the money).
fn queue_dozer(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<()> {
    let queue = &ctx.players.players[player]
        .ai
        .as_ref()
        .expect("a computer player")
        .team_build_queue;
    let in_queue = queue.iter().any(|team| {
        team.work_orders.iter().any(|order| {
            is_kind_of(&ctx.things.templates[order.thing], "DOZER") && !order.is_resource_gatherer
        })
    });
    if in_queue {
        return Ok(());
    }
    let can_build_units = ctx.players.players[player].can_build_units;
    ctx.players.players[player].can_build_units = true;
    let dozer = (0..ctx.things.templates.len())
        .rev()
        .filter(|&t| is_kind_of(&ctx.things.templates[t], "DOZER"))
        .find(|&t| find_factory(list, ctx, player, t, true).is_some());
    if let Some(thing) = dozer {
        let frame_started = ctx.frame;
        let team = ctx.players.players[player]
            .default_team
            .expect("a computer player's default team");
        let mut order = WorkOrder {
            thing,
            factory: INVALID_ID,
            num_required: 1,
            required: true,
            ..WorkOrder::default()
        };
        start_training(list, ctx, player, &mut order);
        let ai = ai_player(ctx, player);
        ai.team_build_queue.insert(
            0,
            TeamInQueue {
                work_orders: vec![order],
                priority_build: true,
                frame_started,
                team,
            },
        );
        ai.team_delay = 0;
    }
    ctx.players.players[player].can_build_units = can_build_units;
    Ok(())
}

/// `AIPlayer::startTraining`, a busy factory being fine: the factory
/// (`BuildAssistant::canMakeUnit`: its queue must have room and the player
/// the money) queues the unit.
fn start_training(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    order: &mut WorkOrder,
) {
    let Some(factory) = find_factory(list, ctx, player, order.thing, true) else {
        return;
    };
    if !is_possible_to_make_unit(list, ctx, factory, order.thing) {
        return;
    }
    let module = production_module(list, ctx, factory).expect("a factory");
    let Some(ModuleData::ProductionUpdate(data)) = module_data(list, ctx, factory, module) else {
        return;
    };
    let max_queue_entries = data.max_queue_entries;
    let count = production(list, ctx, factory).map_or(0, |p| p.queue.len());
    if count as i64 >= i64::from(max_queue_entries) {
        return;
    }
    let cost = calc_cost_to_build(ctx, player, order.thing);
    if i64::from(cost) > i64::from(ctx.players.players[player].money) {
        return;
    }
    queue_create_unit(list, ctx, factory, order.thing, cost);
    order.factory = list.objects[factory].id;
}

/// `AIPlayer::findFactory`: the first finished, unsold factory on the
/// build list that can make the unit and is not busy, or if busy ones are
/// fine, the last one that is. (A factory the player has lost has its
/// entry cleared, which is not ported.)
fn find_factory(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    thing: usize,
    busy_ok: bool,
) -> Option<usize> {
    let mut busy_factory = None;
    for info in &ctx.players.players[player].build_list {
        let Some(factory) = list.find(info.object_id) else {
            continue;
        };
        let status = list.objects[factory].status;
        if controlling_player(list, ctx, factory) != player
            || status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_SOLD) != 0
        {
            continue;
        }
        let Some(queue) = production(list, ctx, factory) else {
            continue;
        };
        if !is_possible_to_make_unit(list, ctx, factory, thing) {
            continue;
        }
        if queue.queue.is_empty() {
            return Some(factory);
        }
        if busy_ok {
            busy_factory = Some(factory);
        }
    }
    busy_factory
}

/// `BuildAssistant::isPossibleToMakeUnit`: the last button of the
/// builder's command set that builds something like the unit, whose
/// template the player must be able to build.
fn is_possible_to_make_unit(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    builder: usize,
    thing: usize,
) -> bool {
    let o = &list.objects[builder];
    let name = if o.command_set_override.is_empty() {
        &ctx.things.templates[o.template].command_set
    } else {
        &o.command_set_override
    };
    let Some(set) = ctx.commands.find_set(name) else {
        return false;
    };
    let found = ctx.commands.sets[set]
        .buttons
        .iter()
        .flatten()
        .filter_map(|&b| {
            let button = &ctx.commands.buttons[b];
            matches!(
                GUI_COMMAND_NAMES[button.command],
                "UNIT_BUILD" | "DOZER_CONSTRUCT"
            )
            .then_some(button.thing_template)
            .flatten()
        })
        .rfind(|&t| is_equivalent_to(ctx, t, thing));
    let player = controlling_player(list, ctx, builder);
    found.is_some_and(|t| can_build(list, ctx, player, t))
}

/// `Player::canBuild`: allowed by the player's switches and the
/// template's status, with every prerequisite met and not at its limit.
fn can_build(list: &ObjectList, ctx: &NewObjectContext<'_>, player: usize, plan: usize) -> bool {
    let p = &ctx.players.players[player];
    let thing = &ctx.things.templates[plan];
    let structure = is_kind_of(thing, "STRUCTURE");
    if (structure && !p.can_build_base) || (!structure && !p.can_build_units) {
        return false;
    }
    match BUILDABLE_STATUS_NAMES[usize::from(thing.buildable)] {
        "No" => return false,
        "Ignore_Prerequisites" => return true,
        "Only_By_AI" if p.ai.is_none() => return false,
        _ => {}
    }
    let mine = || {
        (0..list.objects.len())
            .filter(|&i| list.is_live(i) && controlling_player(list, ctx, i) == player)
    };
    let satisfied = thing.prerequisites.iter().all(|pre| {
        pre.sciences.iter().all(|&s| p.has_science(s))
            && (pre.units.is_empty()
                || pre.units.iter().any(|name| {
                    ctx.things.find_index(name).is_some_and(|unit| {
                        mine().any(|i| is_equivalent_to(ctx, list.objects[i].template, unit))
                    })
                }))
    });
    if !satisfied {
        return false;
    }
    // `canBuildMoreOfType`, counting the living of its kind and, unless a
    // structure, what the player's living factories have queued. The game's superweapon restriction,
    // which limits some templates, is 0 outside a multiplayer game.
    let max = if thing.max_simultaneous_determined_by_superweapon_restriction {
        0
    } else {
        usize::from(thing.max_simultaneous_of_type)
    };
    let link = thing.max_simultaneous_link_key;
    max == 0
        || mine()
            .filter(|&i| !list.objects[i].effectively_dead)
            .map(|i| {
                let o = &list.objects[i];
                let like = is_equivalent_to(ctx, plan, o.template)
                    || (link != NAMEKEY_INVALID
                        && link == ctx.things.templates[o.template].max_simultaneous_link_key);
                let queued = match structure {
                    true => 0,
                    false => {
                        production(list, ctx, i).map_or(0, |p| p.count_unit_type_in_queue(plan))
                    }
                };
                usize::from(like) + queued
            })
            .sum::<usize>()
            < max
}

/// `AIPlayer::doTeamBuilding`: only a player allowed to build units
/// (which a campaign AI is not until a script says so) queues them.
fn do_team_building(ctx: &mut NewObjectContext<'_>, player: usize) -> io::Result<()> {
    if ctx.players.players[player].can_build_units {
        return Err(unsupported(
            "an AI player's units and teams being queued is not ported",
        ));
    }
    Ok(())
}

/// `AIPlayer::onUnitProduced`, from a factory (none at the start of the
/// game does nothing): no work order is kept, so none is found, and the
/// team delay restarts. For a dozer, `supplyTruck`, which the original
/// reads uninitialized when no order is found, is taken as false, so the
/// player's base building restarts too.
pub(crate) fn on_unit_produced(ctx: &mut NewObjectContext<'_>, player: usize, unit: usize) {
    let dozer = is_kind_of(&ctx.things.templates[unit], "DOZER");
    let Some(ai) = ctx.players.players[player].ai.as_mut() else {
        return;
    };
    if dozer {
        ai.build_delay = 0;
        ai.structure_timer = 1;
    }
    ai.team_delay = 0;
}
