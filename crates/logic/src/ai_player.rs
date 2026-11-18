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
use crate::ai::dozer::ai_resume_construction;
use crate::ai::moving::{ai_move_to_position, ai_move_to_position_even_if_sleeping};
use crate::build_assistant::{
    adopt_skirmish_build_list, find_position_around, is_location_legal_to_build, CLEAR_PATH,
    NO_ENEMY_OBJECT_OVERLAP, NO_OBJECT_OVERLAP, TERRAIN_RESTRICTIONS,
};
use crate::collide::{geom_collides_with_geom, CollideInfo};
use crate::contain::is_equivalent_to;
use crate::destroy::destroy_object;
use crate::game_logic::is_kind_of;
use crate::minefield::bounding_circle_radius;
use crate::module::{
    CommandSource, DozerBuildTask, DozerRepairTask, ModuleState, IDLE_COUNTDOWN_DELAY,
};
use crate::object::{
    new_object, set_orientation, set_position, set_weapon_set_flag, NewObjectContext, ObjectId,
    ObjectList, INVALID_ID, OBJECT_STATUS_DESTROYED, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::{self, handle_partition_cell_maintenance, HUGE_DIST};
use crate::pathfind::destination::{
    adjust_to_possible_destination, client_safe_quick_does_path_exist,
};
use crate::pathfind::PATHFIND_CELL_SIZE_F;
use crate::pathfind::{add_object_to_pathfind_map, ai_module, remove_object_from_pathfind_map};
use crate::physics::bounding_sphere_radius;
use crate::player::{AiKind, Relationship};
use crate::production::{production, production_module, queue_create_unit, request_unique_unit_id};
use crate::properties::update_obj_values_from_map_properties;
use crate::terrain::ground_height;
use crate::upgrade::{
    controlling_player, module_data, on_build_complete, template_mask, update_upgrade_modules,
};
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NAMEKEY_INVALID;
use iron_dunes_data::command::GUI_COMMAND_NAMES;
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::thing::{GeometryInfo, BUILDABLE_STATUS_NAMES, GEOMETRY_NAMES};
use iron_dunes_data::upgrade::UPGRADE_TYPE_OBJECT;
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

/// `AI_SLEEP`, the attitude that ignores everything while idle.
const AI_SLEEP: i32 = -2;

const PI: f32 = std::f32::consts::PI;

fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

/// An `AIPlayer` (or `AISkirmishPlayer`): what its constructor sets and
/// its update reads.
#[derive(Debug, Clone, PartialEq)]
pub struct AiPlayer {
    pub kind: AiKind,
    /// `AIPlayer::m_aiDifficulty` (`GameDifficulty`: 0 easy, 1 normal,
    /// 2 hard), set from the slot's `skirmishDifficulty` at a new game.
    pub difficulty: i32,
    pub build_delay: i32,
    pub team_delay: i32,
    /// `m_teamSeconds`, once a script sets it; until then, `AIData`'s.
    pub team_seconds: Option<i32>,
    pub team_timer: i32,
    pub structure_timer: i32,
    pub ready_to_build_team: bool,
    pub ready_to_build_structure: bool,
    pub base_center: [f32; 2],
    pub base_radius: f32,
    pub base_center_set: bool,
    /// `m_teamBuildQueue`, from its head.
    pub team_build_queue: Vec<TeamInQueue>,
    /// `m_teamReadyQueue`, from its head.
    pub team_ready_queue: Vec<TeamInQueue>,
    /// `m_skillsetSelector`: none until it first has points to spend.
    pub skillset_selector: Option<usize>,
    /// `m_frameToCheckEnemy`: the frame the skirmish AI next looks for one.
    pub frame_to_check_enemy: u32,
    /// `AISkirmishPlayer::m_curFlankBaseDefense`.
    pub cur_flank_base_defense: i32,
    /// `AISkirmishPlayer::m_curFrontBaseDefense`.
    pub cur_front_base_defense: i32,
    /// `AISkirmishPlayer::m_curFrontLeftDefenseAngle`.
    pub cur_front_left_defense_angle: f32,
    /// `AISkirmishPlayer::m_curFrontRightDefenseAngle`.
    pub cur_front_right_defense_angle: f32,
    /// `AISkirmishPlayer::m_curLeftFlankLeftDefenseAngle`.
    pub cur_left_flank_left_defense_angle: f32,
    /// `AISkirmishPlayer::m_curLeftFlankRightDefenseAngle`.
    pub cur_left_flank_right_defense_angle: f32,
    /// `AISkirmishPlayer::m_curRightFlankLeftDefenseAngle`.
    pub cur_right_flank_left_defense_angle: f32,
    /// `AISkirmishPlayer::m_curRightFlankRightDefenseAngle`.
    pub cur_right_flank_right_defense_angle: f32,
    /// `AIPlayer::m_curWarehouseID`, beside the supply-center object list.
    pub cur_warehouse_id: ObjectId,
    /// `m_structuresToRepair`, from its head; at most
    /// [`MAX_STRUCTURES_TO_REPAIR`].
    pub structures_to_repair: Vec<ObjectId>,
    /// `m_repairDozer`.
    pub repair_dozer: ObjectId,
    /// `m_repairDozerOrigin`.
    pub repair_dozer_origin: [f32; 3],
    /// `m_dozerQueuedForRepair`.
    pub dozer_queued_for_repair: bool,
    /// `m_dozerIsRepairing`.
    pub dozer_is_repairing: bool,
    /// `m_bridgeTimer`. The original's constructor leaves it unset; the
    /// retail build starts from zero, so the first queued repair is checked
    /// at once.
    pub bridge_timer: i32,
}

/// `AIPlayer::MAX_STRUCTURES_TO_REPAIR`.
pub const MAX_STRUCTURES_TO_REPAIR: usize = 2;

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
    /// `m_reinforcement` and `m_reinforcementID`.
    pub reinforcement: bool,
    pub reinforcement_id: ObjectId,
}

impl WorkOrder {
    /// `isWaitingToBuild`: no factory on it, and more wanted.
    pub(crate) fn is_waiting_to_build(&self) -> bool {
        self.factory == INVALID_ID && self.num_completed < self.num_required
    }
}

impl AiPlayer {
    /// The constructor: neither teams nor structures start until frame 1.
    pub fn new(kind: AiKind) -> Self {
        Self {
            kind,
            difficulty: 1,
            build_delay: 0,
            team_delay: 0,
            team_seconds: None,
            team_timer: 2,
            structure_timer: 2,
            ready_to_build_team: false,
            ready_to_build_structure: false,
            base_center: [0.0; 2],
            base_radius: 0.0,
            base_center_set: false,
            team_build_queue: Vec::new(),
            team_ready_queue: Vec::new(),
            skillset_selector: None,
            frame_to_check_enemy: 0,
            cur_flank_base_defense: 0,
            cur_front_base_defense: 0,
            cur_front_left_defense_angle: 0.0,
            cur_front_right_defense_angle: 0.0,
            cur_left_flank_left_defense_angle: 0.0,
            cur_left_flank_right_defense_angle: 0.0,
            cur_right_flank_left_defense_angle: 0.0,
            cur_right_flank_right_defense_angle: 0.0,
            cur_warehouse_id: INVALID_ID,
            structures_to_repair: Vec::new(),
            repair_dozer: INVALID_ID,
            repair_dozer_origin: [0.0; 3],
            dozer_queued_for_repair: false,
            dozer_is_repairing: false,
            bridge_timer: 0,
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

/// `SUPPLY_CENTER_CLOSE_DIST`.
const SUPPLY_CENTER_CLOSE_DIST: f32 = 20.0 * PATHFIND_CELL_SIZE_F;

/// `Player::getRelationship(curPlayer->getDefaultTeam())`: a player's team
/// override for the player's default team, then its player override, then
/// its ordinary relationship.
fn relationship_to_default_team(
    ctx: &NewObjectContext<'_>,
    from: usize,
    to: usize,
) -> Relationship {
    let Some(team) = ctx.players.players[to].default_team else {
        return Relationship::Neutral;
    };
    let owner = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
    ctx.players.players[from]
        .team_relations
        .get(&team)
        .copied()
        .or_else(|| ctx.players.players[from].relations.get(&owner).copied())
        .unwrap_or(Relationship::Neutral)
}

/// `Team::hasAnyBuildFacility` needs `ThingTemplate::isBuildFacility`, which
/// the original calculates once from every template's prerequisite objects
/// and from `KINDOF_COMMANDCENTER`.
fn build_facility_templates(ctx: &NewObjectContext<'_>) -> Vec<bool> {
    let mut facilities = vec![false; ctx.things.templates.len()];
    for (index, thing) in ctx.things.templates.iter().enumerate() {
        if is_kind_of(thing, "COMMANDCENTER") {
            facilities[index] = true;
        }
        for prerequisite in &thing.prerequisites {
            for unit in &prerequisite.units {
                if let Some(facility) = ctx.things.find_index(unit) {
                    facilities[facility] = true;
                }
            }
        }
    }
    facilities
}

/// `Team::hasAnyUnits`: a living member that is not a structure, projectile
/// or mine.
fn player_has_any_units(list: &ObjectList, ctx: &NewObjectContext<'_>, player: usize) -> bool {
    for &prototype in &ctx.players.players[player].team_prototypes {
        for &team in &ctx.teams.prototypes[prototype].instances {
            for &member in &ctx.teams.teams[team].members {
                let object = &list.objects[member];
                let thing = &ctx.things.templates[object.template];
                if !object.effectively_dead
                    && object.status & OBJECT_STATUS_DESTROYED == 0
                    && !is_kind_of(thing, "STRUCTURE")
                    && !is_kind_of(thing, "PROJECTILE")
                    && !is_kind_of(thing, "MINE")
                {
                    return true;
                }
            }
        }
    }
    false
}

/// `Team::hasAnyObjects`: a living member that is not a projectile, inert or
/// mine.
fn player_has_any_objects(list: &ObjectList, ctx: &NewObjectContext<'_>, player: usize) -> bool {
    for &prototype in &ctx.players.players[player].team_prototypes {
        for &team in &ctx.teams.prototypes[prototype].instances {
            for &member in &ctx.teams.teams[team].members {
                let object = &list.objects[member];
                let thing = &ctx.things.templates[object.template];
                if !object.effectively_dead
                    && object.status & OBJECT_STATUS_DESTROYED == 0
                    && !is_kind_of(thing, "PROJECTILE")
                    && !is_kind_of(thing, "INERT")
                    && !is_kind_of(thing, "MINE")
                {
                    return true;
                }
            }
        }
    }
    false
}

/// `Team::hasAnyBuildFacility`: any member's template is a build facility,
/// whether or not the object is alive.
fn player_has_any_build_facility(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    facilities: &[bool],
) -> bool {
    for &prototype in &ctx.players.players[player].team_prototypes {
        for &team in &ctx.teams.prototypes[prototype].instances {
            for &member in &ctx.teams.teams[team].members {
                if facilities[list.objects[member].template] {
                    return true;
                }
            }
        }
    }
    false
}

/// `AIPlayer::getPlayerStructureBounds`: the low and high corners of every
/// structure on the player's teams, both at zero when it has none.
pub(crate) fn player_structure_bounds(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
) -> ([f32; 2], [f32; 2]) {
    let mut lo = [0.0; 2];
    let mut hi = [0.0; 2];
    let mut first = true;
    for &prototype in &ctx.players.players[player].team_prototypes {
        for &team in &ctx.teams.prototypes[prototype].instances {
            for &member in &ctx.teams.teams[team].members {
                let object = &list.objects[member];
                if !is_kind_of(&ctx.things.templates[object.template], "STRUCTURE") {
                    continue;
                }
                let [x, y, _] = object.position;
                if first {
                    lo = [x, y];
                    hi = [x, y];
                    first = false;
                } else {
                    if lo[0] > x {
                        lo[0] = x;
                    }
                    if lo[1] > y {
                        lo[1] = y;
                    }
                    if hi[0] < x {
                        hi[0] = x;
                    }
                    if hi[1] < y {
                        hi[1] = y;
                    }
                }
            }
        }
    }
    (lo, hi)
}

fn is_skirmish_ai(ctx: &NewObjectContext<'_>, player: usize) -> bool {
    ctx.players.players[player]
        .ai
        .as_ref()
        .is_some_and(|ai| ai.kind == AiKind::Skirmish)
}

/// `AISkirmishPlayer::acquireEnemy`: keep a healthy current enemy, otherwise
/// take the nearest enemy player by its structure bounds' center, with the
/// fudge for a crippled enemy and the penalties for what the other skirmish
/// AIs already target.
fn acquire_enemy(list: &ObjectList, ctx: &mut NewObjectContext<'_>, player: usize) {
    let current_enemy = ctx.players.players[player].current_enemy;
    let facilities = build_facility_templates(ctx);
    if let Some(current) = current_enemy {
        let in_bad_shape = !player_has_any_units(list, ctx, current)
            || !player_has_any_build_facility(list, ctx, current, &facilities);
        if !in_bad_shape {
            return;
        }
    }

    let player_count = ctx.players.player_count;
    let base = ctx.players.players[player]
        .ai
        .as_ref()
        .expect("a skirmish computer player")
        .base_center;
    let mut best_enemy = None;
    let mut best_distance_sqr = HUGE_DIST * HUGE_DIST;
    for i in 0..player_count {
        if relationship_to_default_team(ctx, player, i) != Relationship::Enemies {
            continue;
        }
        if !player_has_any_objects(list, ctx, i) {
            continue;
        }
        let in_bad_shape = !player_has_any_units(list, ctx, i)
            || !player_has_any_build_facility(list, ctx, i, &facilities);
        let (lo, hi) = player_structure_bounds(list, ctx, i);
        let enemy_center = [lo[0] + (hi[0] - lo[0]) / 2.0, lo[1] + (hi[1] - lo[1]) / 2.0];
        let (dx, dy) = (enemy_center[0] - base[0], enemy_center[1] - base[1]);
        let mut distance_sqr = dx * dx + dy * dy;
        if in_bad_shape {
            distance_sqr = HUGE_DIST * HUGE_DIST * 0.5;
        }
        for k in 0..player_count {
            if k == i {
                continue;
            }
            if !is_skirmish_ai(ctx, k) {
                continue;
            }
            let other_enemy = get_ai_enemy(list, ctx, k);
            if other_enemy == Some(i) {
                distance_sqr += 500.0 * 500.0;
            }
            if other_enemy == Some(player) {
                distance_sqr -= 25.0 * 25.0;
                if distance_sqr < 0.0 {
                    distance_sqr = 0.0;
                }
            }
        }
        if distance_sqr < best_distance_sqr {
            best_enemy = Some(i);
            best_distance_sqr = distance_sqr;
        }
    }
    if let Some(best) = best_enemy {
        if current_enemy != Some(best) {
            ctx.players.players[player].current_enemy = Some(best);
        }
    }
}

/// `Player::getCurrentEnemy`: `m_ai->getAiEnemy()`, which only a skirmish
/// player answers (and looks again every five seconds when asked); other
/// computer players and humans have none (`Player.cpp:1173-1176`).
pub(crate) fn current_enemy(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> Option<usize> {
    if is_skirmish_ai(ctx, player) {
        get_ai_enemy(list, ctx, player)
    } else {
        None
    }
}

/// `AISkirmishPlayer::getAiEnemy`: look again every five seconds.
pub(crate) fn get_ai_enemy(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> Option<usize> {
    let frame = ctx.frame;
    let frame_to_check = ctx.players.players[player]
        .ai
        .as_ref()
        .expect("a skirmish computer player")
        .frame_to_check_enemy;
    if frame >= frame_to_check {
        ctx.players.players[player]
            .ai
            .as_mut()
            .expect("a skirmish computer player")
            .frame_to_check_enemy = frame.wrapping_add(5 * LOGICFRAMES_PER_SECOND as u32);
        acquire_enemy(list, ctx, player);
    }
    ctx.players.players[player].current_enemy
}

/// `AIPlayer::findSupplyCenter`: the friendly warehouse with the cash that is
/// closest to the base and has no supply center of the player's near it,
/// asking half as much until the cash wanted is 100 or less. A skirmish
/// player's enemy makes a warehouse nearer to the enemy's structure center
/// than 60/40 to ours unsuitable.
pub(crate) fn find_supply_center(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    mut minimum_cash: i32,
    enemy: Option<usize>,
) -> io::Result<Option<usize>> {
    let ai = ctx.players.players[player]
        .ai
        .as_ref()
        .expect("a computer player");
    let base = ai.base_center;
    let enemy_center = enemy.map(|enemy| {
        let (lo, hi) = player_structure_bounds(list, ctx, enemy);
        [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5]
    });
    loop {
        let mut best: Option<(usize, f32)> = None;
        for object in (0..list.objects.len()).rev() {
            let thing = &ctx.things.templates[list.objects[object].template];
            if !is_kind_of(thing, "STRUCTURE") || !is_kind_of(thing, "SUPPLY_SOURCE") {
                continue;
            }
            let boxes = list.objects[object]
                .modules
                .iter()
                .find_map(|m| match &m.state {
                    crate::module::ModuleState::Dock(dock) if dock.is_warehouse => {
                        Some(dock.boxes_stored)
                    }
                    _ => None,
                });
            let Some(boxes) = boxes else {
                continue;
            };
            if boxes * ctx.base_value_per_supply_box < minimum_cash {
                continue;
            }
            let owner = controlling_player(list, ctx, object);
            if ctx.players.players[player].relations.get(&owner) == Some(&Relationship::Enemies) {
                continue;
            }
            let center = list.objects[object].position;
            let radius =
                SUPPLY_CENTER_CLOSE_DIST + bounding_circle_radius(&list.objects[object].geometry);
            let near = crate::partition::closest_object_to_position_by_sphere(
                list,
                center,
                radius,
                |other| {
                    Ok(is_kind_of(
                        &ctx.things.templates[list.objects[other].template],
                        "CASH_GENERATOR",
                    ) && controlling_player(list, ctx, other) == player
                        && !list.objects[other].off_map)
                },
            )?;
            if near.is_some() {
                continue;
            }
            let (dx, dy) = (center[0] - base[0], center[1] - base[1]);
            let dist_sqr = dx * dx + dy * dy;
            if let Some(enemy_center) = enemy_center {
                // The original multiplies by the double literal 0.4 on the
                // left and the float literal 0.6f on the right.
                let (ex, ey) = (center[0] - enemy_center[0], center[1] - enemy_center[1]);
                let enemy_dist_sqr = ex * ex + ey * ey;
                if f64::from(dist_sqr) * 0.4 > f64::from(enemy_dist_sqr * 0.6_f32) {
                    continue;
                }
            }
            if best.is_none_or(|(_, closest)| closest > dist_sqr) {
                best = Some((object, dist_sqr));
            }
        }
        if let Some((object, _)) = best {
            return Ok(Some(object));
        }
        minimum_cash /= 2;
        if minimum_cash <= 100 {
            return Ok(None);
        }
    }
}

/// `AIPlayer::isLocationSafe` for a thing of this size: no living enemy near
/// that is seen and significant, other than harvesters and dozers.
pub(crate) fn is_location_safe(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    position: [f32; 3],
    geometry: &GeometryInfo,
) -> io::Result<bool> {
    let radius = ctx.ai_data.supply_center_safe_radius + bounding_circle_radius(geometry);
    let enemy =
        crate::partition::closest_object_to_position_by_sphere(list, position, radius, |other| {
            let o = &list.objects[other];
            let thing = &ctx.things.templates[o.template];
            let owner = controlling_player(list, ctx, other);
            Ok(
                ctx.players.players[player].relations.get(&owner) == Some(&Relationship::Enemies)
                    && !o.effectively_dead
                    && !(o.status & crate::death::status_bit("STEALTHED") != 0
                        && o.status
                            & (crate::death::status_bit("DETECTED")
                                | crate::death::status_bit("DISGUISED"))
                            == 0)
                    && !crate::ai::mood::is_insignificant_building(list, ctx, other)
                    && !is_kind_of(thing, "HARVESTER")
                    && !is_kind_of(thing, "DOZER"),
            )
        })?;
    Ok(enemy.is_none())
}

/// A context a caller can borrow either way. Scripts evaluate conditions with
/// a mutable context, so a skirmish AI can acquire and remember its enemy;
/// older immutable callers can ask a campaign AI's question but cannot acquire
/// a skirmish enemy.
pub trait AiContext<'b> {
    fn context(&self) -> &NewObjectContext<'b>;
    fn context_mut(&mut self) -> Option<&mut NewObjectContext<'b>>;
}

impl<'b> AiContext<'b> for &NewObjectContext<'b> {
    fn context(&self) -> &NewObjectContext<'b> {
        self
    }

    fn context_mut(&mut self) -> Option<&mut NewObjectContext<'b>> {
        None
    }
}

impl<'b> AiContext<'b> for &mut NewObjectContext<'b> {
    fn context(&self) -> &NewObjectContext<'b> {
        self
    }

    fn context_mut(&mut self) -> Option<&mut NewObjectContext<'b>> {
        Some(&mut **self)
    }
}

/// `Player::isSupplySourceSafe`: only a computer player asks; a warehouse
/// that does not exist is safe.
pub fn is_supply_source_safe<'b, C: AiContext<'b>>(
    list: &ObjectList,
    mut context: C,
    player: usize,
    min_supplies: i32,
) -> io::Result<bool> {
    if context.context().players.players[player].ai.is_none() {
        return Ok(true);
    }
    let skirmish = context.context().players.players[player]
        .ai
        .as_ref()
        .expect("a computer player")
        .kind
        == AiKind::Skirmish;
    let enemy = if !skirmish {
        None
    } else if let Some(ctx) = context.context_mut() {
        get_ai_enemy(list, ctx, player)
    } else {
        return Err(unsupported(
            "a skirmish computer's supply query needs a mutable game context",
        ));
    };
    let ctx = context.context();
    let Some(warehouse) = find_supply_center(list, ctx, player, min_supplies, enemy)? else {
        return Ok(true);
    };
    let o = &list.objects[warehouse];
    is_location_safe(
        list,
        ctx,
        player,
        o.position,
        &ctx.things.templates[o.template].geometry,
    )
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

/// `Player::newMap`: an `AISkirmishPlayer` takes its side's build list,
/// adjusted to the start, and a plain `AIPlayer` puts the factories the
/// player has at the head of its build list as they are found, with no
/// rebuilds. The base's center and radius are then taken from the list,
/// except when a skirmish player has no side list, which is skipped as
/// is the factory scan. Finally each entry the list starts from is built
/// now if initially built, or else gains a rebuild, as its first build
/// uses one; a skirmish player's existing list still goes through this
/// when no side list was found.
fn new_map_for(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<()> {
    let skirmish = ctx.players.players[player]
        .ai
        .as_ref()
        .expect("a computer player")
        .kind
        == AiKind::Skirmish;
    let first = if skirmish {
        if adopt_skirmish_build_list(list, ctx, player)? {
            compute_center_and_radius_of_base(ctx, player);
        }
        0
    } else {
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
        factories
    };
    for index in first..ctx.players.players[player].build_list.len() {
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

/// `AIPlayer::buildStructureNow`: the entry's object, a structure or a
/// unit, is made out of thin air (`buildObjectNow`), given the entry's
/// name, health and unsellability as map properties, and finished: not
/// under construction, its upgrades update, the script it attaches runs
/// as it, and a supply center's entry wants gatherers. Its rally point
/// stays as it is: the original never applies the entry's offset.
fn build_structure_now(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    plan: usize,
    index: usize,
) -> io::Result<()> {
    let info = &ctx.players.players[player].build_list[index];
    let (location, angle) = (info.location, info.angle);
    let script = info.script.clone();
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
    let Some(made) = build_object_now(list, ctx, player, plan, location, angle)? else {
        return Ok(());
    };
    update_obj_values_from_map_properties(list, made, &properties, ctx)?;
    let id = list.objects[made].id;
    let frame = ctx.frame;
    let info = &mut ctx.players.players[player].build_list[index];
    info.object_id = id;
    info.object_timestamp = frame + 1;
    list.objects[made].status &= !(OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_RECONSTRUCTING);
    update_upgrade_modules(list, made, ctx)?;
    crate::script_engine::add_object_to_cache(list, made);
    crate::script_engine::run_object_script(list, ctx, &script, made)?;
    check_for_supply_center(list, ctx, player, index, made);
    Ok(())
}

/// `AIPlayer::checkForSupplyCenter`: a building with a
/// `SupplyCenterDockUpdate` wants the gatherers its side's `AIData` gives
/// for the AI's difficulty (`m_difficulty`, `ea-AIPlayer.cpp:195-215`), and
/// one more that comes with it, from none yet (-1).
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
    let difficulty = ctx.players.players[player]
        .ai
        .as_ref()
        .map_or(crate::player::DIFFICULTY_NORMAL, |ai| ai.difficulty);
    let desired = ctx
        .ai_data
        .side_info(side)
        .map_or(0, |info| match difficulty {
            crate::player::DIFFICULTY_EASY => info.easy,
            crate::player::DIFFICULTY_HARD => info.hard,
            crate::player::DIFFICULTY_NORMAL => info.normal,
            _ => 0,
        });
    let info = &mut ctx.players.players[player].build_list[index];
    info.is_supply_building = true;
    info.current_gatherers = -1;
    info.desired_gatherers = desired + 1;
}

/// `BuildAssistant::buildObjectNow` with no constructor object: what the
/// site can clear is cleared, and what it can move moves (a computer
/// player builds whether or not they do). The object is made on the
/// player's default team, under construction if a structure and with no
/// starting status if a unit, and placed on the ground. A structure's
/// pathfinding footprint is made twice over as the player hears of it
/// (`onStructureConstructionComplete`, which also counts its energy,
/// and whose speech is the client's), and with the AI's delays restarted
/// (`onStructureProduced`, finding no entry yet for the object, nor a
/// rebuild hole making it). Its create modules are told it is built, and
/// it looks at once.
pub(crate) fn build_object_now(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    plan: usize,
    location: [f32; 3],
    angle: f32,
) -> io::Result<Option<usize>> {
    // A constructorless build cannot fail `isPossibleToMakeUnit`; only a
    // human player's site with something unmovable on it makes nothing.
    build_object_now_with_constructor(list, ctx, None, player, plan, location, angle)
}

/// `BuildAssistant::buildObjectNow`: a non-null constructor must be able to
/// make the thing; the site's removable objects are cleared and what can
/// move moves (a computer player builds whether or not they do; a human
/// player's build makes nothing if anything on the site could not). A dozer
/// constructing anything but a line build stops what it is doing and takes
/// a construct task instead; every other constructor instantiates the
/// object at once, as the no-constructor path does. A structure's
/// completion callbacks are simulated without clearing its starting
/// under-construction status: only a matching AI build-list entry or the
/// dozer finishing it does that.
pub(crate) fn build_object_now_with_constructor(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    constructor: Option<usize>,
    player: usize,
    plan: usize,
    location: [f32; 3],
    angle: f32,
) -> io::Result<Option<usize>> {
    if let Some(constructor) = constructor {
        debug_assert_eq!(
            controlling_player(list, ctx, constructor),
            player,
            "buildObjectNow: constructor object player is not the controlling player"
        );
        if !is_possible_to_make_unit(list, ctx, constructor, plan) {
            return Ok(None);
        }
    }
    clear_removable_for_construction(list, ctx, plan, location, angle)?;
    if !move_objects_for_construction(list, ctx, player, plan, location, angle)?
        && ctx.players.players[player].player_type == crate::player::PlayerType::Human
    {
        // A human's build fails when something on the site cannot move;
        // the AI gets to cheat.
        return Ok(None);
    }
    if let Some(constructor) = constructor {
        let dozer = is_kind_of(
            &ctx.things.templates[list.objects[constructor].template],
            "DOZER",
        );
        let line_build = is_kind_of(&ctx.things.templates[plan], "LINEBUILD");
        if dozer && !line_build {
            if ai_module(list, constructor).is_none() {
                return Ok(None);
            }
            ai_idle(list, ctx, constructor)?;
            return construct(list, ctx, player, constructor, plan, location, angle, false);
        }
    }
    instantiate_object(list, ctx, player, constructor, plan, location, angle).map(Some)
}

/// `BuildAssistant::buildObjectLineNow`: the line's places are tiled
/// first ([`build_tiled_locations`](crate::build_assistant::build_tiled_locations)),
/// each the template's major diameter apart and at most `MaxLineBuildObjects`,
/// then each is built in turn by `buildObjectNow` with the same
/// constructor, angle and owner.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_object_line_now(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    constructor: usize,
    plan: usize,
    start: [f32; 3],
    end: [f32; 3],
    angle: f32,
    player: usize,
) -> io::Result<()> {
    let object_size = ctx.things.templates[plan].geometry.major_radius * 2.0;
    let max_objects = ctx.minefield.max_line_build_objects;
    let positions = crate::build_assistant::build_tiled_locations(
        list,
        ctx,
        plan,
        angle,
        start,
        end,
        object_size,
        max_objects,
        Some(constructor),
    )?;
    for pos in positions {
        build_object_now_with_constructor(list, ctx, Some(constructor), player, plan, pos, angle)?;
    }
    Ok(())
}

/// The else branch of `BuildAssistant::buildObjectNow` (a line build with
/// a dozer, or a script's build with no constructor): the object is made
/// on the player's default team, a structure under construction and a
/// unit with no starting status, the constructor its producer when there
/// is one, placed on the ground and oriented, and registered on the
/// pathfinder. A structure's completion callbacks are simulated (the
/// footprint again, its energy, and the AI's delays restarted). A unit's
/// `onUnitCreated` only scores it here (its creation notification is not
/// kept, and its AI callback finds no factory), and
/// its voice is the client's; its create modules are told it is built,
/// and it looks at once.
fn instantiate_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    constructor: Option<usize>,
    plan: usize,
    location: [f32; 3],
    angle: f32,
) -> io::Result<usize> {
    let thing = &ctx.things.templates[plan];
    let structure = is_kind_of(thing, "STRUCTURE");
    let status = if structure {
        OBJECT_STATUS_UNDER_CONSTRUCTION
    } else {
        0
    };
    let team = ctx.players.players[player].default_team;
    let made = new_object(list, ctx, plan, team, status)?;
    if let Some(constructor) = constructor {
        list.objects[made].producer = list.objects[constructor].id;
    }
    let ground = [
        location[0],
        location[1],
        ground_height(ctx.terrain, location[0], location[1]),
    ];
    set_position(list, ctx, made, ground)?;
    set_orientation(list, ctx, made, angle)?;
    add_object_to_pathfind_map(list, ctx, made);
    // `onStructureConstructionComplete` or `onUnitCreated` scores it.
    if structure {
        remove_object_from_pathfind_map(list, ctx, made)?;
        add_object_to_pathfind_map(list, ctx, made);
        crate::score_keeper::structure_completed(list, ctx, player, made, false);
        // `structure->friend_adjustPowerForPlayer(TRUE)`
        // (`reference/ea-Player.cpp:1685`): the structure still carries its
        // starting under-construction status, which `objectEnteringInfluence`
        // does not check, so its energy counts at once.
        let controller = controlling_player(list, ctx, made);
        crate::energy::adjust_power_for_player(list, ctx, made, controller, true);
        // `if( m_ai ) m_ai->onStructureProduced(...)`: a human's line
        // build has no AI to tell.
        if let Some(ai) = ctx.players.players[player].ai.as_mut() {
            ai.team_delay = 0;
            ai.build_delay = 0;
        }
    } else {
        crate::score_keeper::add_object_built(list, ctx, player, made);
    }
    on_build_complete(list, made, ctx)?;
    handle_partition_cell_maintenance(list, ctx, made);
    Ok(made)
}

/// `PartitionManager::iteratePotentialCollisions`, in three dimensions:
/// the objects the geometry there would collide with, within its bounding
/// sphere and a little more.
pub(crate) fn potential_collisions(
    list: &ObjectList,
    geometry: GeometryInfo,
    position: [f32; 3],
    angle: f32,
    use_2d: bool,
) -> io::Result<Vec<usize>> {
    let this = CollideInfo {
        position,
        geom: geometry,
        angle,
    };
    let max_dist = bounding_sphere_radius(&geometry) * 1.1;
    let collides = |other: usize| {
        let o = &list.objects[other];
        Ok(geom_collides_with_geom(
            &this,
            &CollideInfo {
                position: o.position,
                geom: o.geometry,
                angle: o.orientation,
            },
        ))
    };
    if use_2d {
        partition::objects_in_range_of_position_2d(list, position, max_dist, collides)
    } else {
        partition::objects_in_range_of_position_3d(list, position, max_dist, collides)
    }
}

/// `BuildAssistant::isRemovableForConstruction`. An INERT object is never
/// removable, even when effectively dead: the `DEBUG_CRASH` before that
/// `return FALSE` is compiled out of the release build
/// (ea-BuildAssistant.cpp:1362-1366).
pub(crate) fn is_removable_for_construction(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> bool {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    if is_kind_of(thing, "INERT") {
        return false;
    }
    is_kind_of(thing, "SHRUBBERY") || is_kind_of(thing, "CLEARED_BY_BUILD") || o.effectively_dead
}

/// `BuildAssistant::clearRemovableForConstruction`: what is removable on
/// the site and not always selectable would be destroyed, which is not
/// ported. The terrain's trees and props it also removes are the client's.
fn clear_removable_for_construction(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    plan: usize,
    location: [f32; 3],
    angle: f32,
) -> io::Result<()> {
    let geometry = ctx.things.templates[plan].geometry;
    for them in potential_collisions(list, geometry, location, angle, false)? {
        let thing = &ctx.things.templates[list.objects[them].template];
        if is_removable_for_construction(list, ctx, them) && !is_kind_of(thing, "ALWAYS_SELECTABLE")
        {
            destroy_object(list, ctx, them)?;
        }
    }
    list.fx_events
        .push(crate::fx_events::FxEvent::ClearedForConstruction {
            position: location,
            geometry,
            angle,
        });
    Ok(())
}

/// `BuildAssistant::moveObjectsForConstruction`, over a box the size of
/// the structure (its own geometry if a box). Mines and inert things
/// stay, and neither what was cleared nor what is always selectable
/// counts. A neutral or allied object with an AI is sent to a random
/// place around the site, between half and one and a half times the
/// fudged distance to the box's corner, even if asleep; the others cannot
/// move. Answers whether everything could, which only a human's build
/// heeds; every object is still visited.
fn move_objects_for_construction(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    plan: usize,
    location: [f32; 3],
    angle: f32,
) -> io::Result<bool> {
    let mut any_unmovables = false;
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
    for them in potential_collisions(list, geometry, location, angle, false)? {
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
            any_unmovables = true;
            continue;
        }
        let Some(module) = ai_module(list, them) else {
            any_unmovables = true;
            continue;
        };
        let varied_radius = ctx.random.real_f32(0.5, 1.5) * radius;
        let dir = ctx.random.real_f32(-PI, PI);
        let destination = [
            // `moveObjectsForConstruction` multiplies the cosine on the x87 stack
            // and stores the sine first (`0x601879`-`0x6018a8`).
            location[0]
                + iron_dunes_core::fast_math::x87_mul_ext(
                    varied_radius,
                    iron_dunes_core::fast_math::x87_sin_cos_ext(dir).1,
                ),
            location[1] + iron_dunes_core::fast_math::x87_sin(dir) * varied_radius,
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
    Ok(!any_unmovables)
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

/// `PlayerList::update`: each player's `Player::update`, which runs a
/// computer player's `AIPlayer::update` and then the power-sabotage
/// expiry. A player's teams' generic scripts, between the two, and the
/// academy stats after are not ported (no team runs a generic script yet).
pub(crate) fn update_players(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    for player in 0..ctx.players.players.len() {
        if ctx.players.players[player].ai.is_some() {
            update(list, ctx, player)?;
        }
        crate::player::Player::update(list, ctx, player)?;
    }
    Ok(())
}

/// `AIPlayer::update`. No queued team is ever ready, so the ready queue
/// is empty ([`check_queued_teams`]); bridge repairs run last.
fn update(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, player: usize) -> io::Result<()> {
    do_base_building(list, ctx, player)?;
    crate::ai_team::check_ready_teams(list, ctx, player)?;
    crate::ai_team::check_queued_teams(list, ctx, player)?;
    crate::ai_team::do_team_building(list, ctx, player)?;
    do_upgrades_and_skills(list, ctx, player)?;
    update_bridge_repair(list, ctx, player)
}

/// `AIPlayer::repairStructure`: a live object whose body is not pristine
/// joins the repair queue, once, unless the queue is full. A missing
/// object, or one without a body, is left alone.
pub fn repair_structure(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    structure: ObjectId,
) {
    if ctx.players.players[player].ai.is_none() {
        return;
    }
    let Some(structure) = list.find(structure) else {
        return;
    };
    if crate::body::damage_state(list, structure) == crate::body::BODY_PRISTINE {
        return;
    }
    let id = list.objects[structure].id;
    let ai = ai_player(ctx, player);
    if ai.structures_to_repair.contains(&id) {
        return;
    }
    if ai.structures_to_repair.len() >= MAX_STRUCTURES_TO_REPAIR {
        return;
    }
    ai.structures_to_repair.push(id);
}

/// `DozerAIUpdate::isAnyTaskPending`: only the build and repair tasks the
/// port models count.
fn dozer_has_any_task(list: &ObjectList, dozer: usize) -> bool {
    let Some(module) = ai_module(list, dozer) else {
        return false;
    };
    let ModuleState::Ai(state) = &list.objects[dozer].modules[module].state else {
        return false;
    };
    state
        .dozer
        .as_ref()
        .is_some_and(|d| d.build_task.is_some() || d.repair_task.is_some())
}

/// `AIPlayer::updateBridgeRepair` (`reference/ea-AIPlayer.cpp:2320-2408`):
/// once a second the queue's head is looked up, missing entries dropped.
/// With no repair dozer, the closest dozer is taken, remembered with where
/// it stood, and sent through `aiRepair`, or one is queued; while one is
/// queued, the pass waits for `onUnitProduced` to reserve it. With one, the
/// dozer is retried until its task ends with the bridge pristine; that
/// entry then leaves the queue, and with none left the dozer goes home to
/// the base center (or where it started). A repair dozer that died clears
/// the choice and checks again next frame. The order is `CMD_FROM_AI`, and
/// retail's `canRepairObject` still refuses bridge and bridge-tower targets,
/// so a stock bridge starts no task and is retried.
fn update_bridge_repair(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<()> {
    if ai_player(ctx, player).structures_to_repair.is_empty() {
        return Ok(());
    }
    {
        let ai = ai_player(ctx, player);
        ai.bridge_timer -= 1;
        if ai.bridge_timer > 0 {
            return Ok(());
        }
        ai.bridge_timer = LOGICFRAMES_PER_SECOND;
    }
    let mut bridge = None;
    while bridge.is_none() {
        let head = ai_player(ctx, player).structures_to_repair.first().copied();
        let Some(id) = head else {
            break;
        };
        if let Some(object) = list.find(id) {
            bridge = Some(object);
        } else {
            ai_player(ctx, player).structures_to_repair.remove(0);
        }
    }
    let Some(bridge) = bridge else {
        return Ok(());
    };
    let bridge_position = list.objects[bridge].position;
    let bridge_state = crate::body::damage_state(list, bridge);

    if ai_player(ctx, player).repair_dozer == INVALID_ID {
        ai_player(ctx, player).dozer_is_repairing = false;
        // "we're waiting for one": the produced dozer is handed over by
        // `onUnitProduced`, which reserves it and clears the flag.
        if ai_player(ctx, player).dozer_queued_for_repair {
            return Ok(());
        }
        let dozer = find_dozer(list, ctx, player, bridge_position)?;
        if let Some(dozer) = dozer {
            let dozer_id = list.objects[dozer].id;
            let origin = list.objects[dozer].position;
            {
                let ai = ai_player(ctx, player);
                ai.repair_dozer = dozer_id;
                ai.repair_dozer_origin = origin;
                ai.dozer_is_repairing = true;
            }
            return private_repair(list, ctx, dozer, bridge);
        }
        // `findDozer` queues only when the player has no dozer at all; a
        // dozer busy building makes it return null without one, so
        // `updateBridgeRepair` queues one itself (`queueDozer` is a no-op
        // when one is already on the way).
        queue_dozer(list, ctx, player)?;
        ai_player(ctx, player).dozer_queued_for_repair = true;
        return Ok(());
    }

    let Some(dozer) = list.find(ai_player(ctx, player).repair_dozer) else {
        let ai = ai_player(ctx, player);
        ai.repair_dozer = INVALID_ID;
        ai.bridge_timer = 0;
        return Ok(());
    };
    if ai_player(ctx, player).dozer_is_repairing {
        if dozer_has_any_task(list, dozer) {
            return Ok(());
        }
        if bridge_state == crate::body::BODY_PRISTINE {
            let ai = ai_player(ctx, player);
            ai.structures_to_repair.remove(0);
            ai.dozer_is_repairing = false;
            if ai.structures_to_repair.is_empty() {
                let mut pos = if ai.base_center_set {
                    [ai.base_center[0], ai.base_center[1], 0.0]
                } else {
                    ai.repair_dozer_origin
                };
                adjust_to_possible_destination(list, ctx, dozer, &mut pos)?;
                let module = ai_module(list, dozer).expect("a dozer's AI");
                return ai_move_to_position(list, ctx, dozer, module, pos, CommandSource::Ai);
            }
        }
    }
    private_repair(list, ctx, dozer, bridge)?;
    ai_player(ctx, player).dozer_is_repairing = true;
    Ok(())
}

/// `AIPlayer::doUpgradesAndSkills`, from frame 2, with points to spend:
/// a skirmish player picks at random among its side's skill sets, up to
/// the first that is empty after the first, and any other player takes
/// the first. It buys what it can of its set, in order.
fn do_upgrades_and_skills(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<()> {
    if ctx.frame < 2 || ctx.players.players[player].science_purchase_points <= 0 {
        return Ok(());
    }
    let ai_data = ctx.ai_data;
    let Some(side_info) = ai_data.side_info(&ctx.players.players[player].side) else {
        return Ok(());
    };
    let selector = match ai_player(ctx, player).skillset_selector {
        Some(selector) => selector,
        None => {
            let limit = side_info.skill_sets[1..]
                .iter()
                .take_while(|set| !set.is_empty())
                .count();
            let selector = if ai_player(ctx, player).kind == AiKind::Skirmish {
                ctx.random.inclusive_i32(0, limit as i32) as usize
            } else {
                0
            };
            ai_player(ctx, player).skillset_selector = Some(selector);
            selector
        }
    };
    for &science in &side_info.skill_sets[selector] {
        crate::special_power::attempt_to_purchase_science(list, ctx, player, science)?;
    }
    Ok(())
}

/// `AIPlayer::doBaseBuilding`: the structure timer runs down until ready,
/// and every two seconds a ready player processes its build list.
/// `AISkirmishPlayer::doBaseBuilding` (retail 0x76d170) is the same but
/// caps the running structure timer at three seconds (0x76d19f-0x76d1a4),
/// so a skirmish AI waits at most 90 frames between structures whatever
/// its `StructureSeconds`.
fn do_base_building(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<()> {
    if !ctx.players.players[player].can_build_base {
        return Ok(());
    }
    let skirmish = is_skirmish_ai(ctx, player);
    let ai = ai_player(ctx, player);
    if !ai.ready_to_build_structure {
        ai.structure_timer -= 1;
        if ai.structure_timer <= 0 {
            ai.ready_to_build_structure = true;
            ai.build_delay = 0;
        }
        if skirmish && ai.structure_timer > 3 * LOGICFRAMES_PER_SECOND {
            ai.structure_timer = 3 * LOGICFRAMES_PER_SECOND;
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
/// pass. An entry's building gone or captured is rebuilt after the
/// delay, or a gone one from the hole it left.
fn process_base_building(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<()> {
    if ctx.players.players[player]
        .ai
        .as_ref()
        .is_some_and(|ai| ai.kind == AiKind::Skirmish)
    {
        return crate::ai::skirmish_build::process_skirmish_base_building(list, ctx, player);
    }
    for index in 0..ctx.players.players[player].build_list.len() {
        let info = &ctx.players.players[player].build_list[index];
        if info.template_name.is_empty() {
            continue;
        }
        let Some(plan) = ctx.things.find_index(&info.template_name) else {
            continue;
        };
        let buildable = info.num_rebuilds > 0 || info.num_rebuilds == UNLIMITED_REBUILDS;
        let mut id = info.object_id;
        let info_id = id;
        if id != INVALID_ID {
            let building = list.find(id);
            let ours = building.filter(|&b| controlling_player(list, ctx, b) == player);
            if let Some(building) = ours {
                if list.objects[building].status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
                    let builder = list.find(list.objects[building].builder);
                    let at = list.objects[building].position;
                    let builder = match builder {
                        Some(builder) => Some(builder),
                        None => find_dozer(list, ctx, player, at)?
                            .filter(|&d| ai_module(list, d).is_some()),
                    };
                    let Some(builder) = builder else {
                        continue;
                    };
                    ai_resume_construction(list, ctx, builder, building)?;
                }
            } else {
                // Gone or captured: to be rebuilt after the delay.
                let frame = ctx.frame;
                let info = &mut ctx.players.players[player].build_list[index];
                info.object_id = INVALID_ID;
                info.object_timestamp = frame + 1;
                id = INVALID_ID;
                // A gone one is rebuilt from the hole it left, if any. The
                // original scans its object list newest first, so the last
                // hole whose spawner is the prior building wins.
                if building.is_none() {
                    let slots: Vec<usize> = list.slots().collect();
                    for o in slots.into_iter().rev() {
                        if !list.is_live(o)
                            || !is_kind_of(
                                &ctx.things.templates[list.objects[o].template],
                                "REBUILD_HOLE",
                            )
                        {
                            continue;
                        }
                        let spawner = list.objects[o].modules.iter().find_map(|m| match &m.state {
                            ModuleState::RebuildHole(hole) => Some(hole.spawner_id),
                            _ => None,
                        });
                        if spawner == Some(info_id) {
                            id = list.objects[o].id;
                            ctx.players.players[player].build_list[index].object_id = id;
                        }
                    }
                }
            }
        }
        let info = &mut ctx.players.players[player].build_list[index];
        if id == INVALID_ID && info.object_timestamp > 0 {
            let delay = ctx
                .ai_data
                .rebuild_delay_seconds
                .wrapping_mul(LOGICFRAMES_PER_SECOND) as u32;
            if info.object_timestamp.wrapping_add(delay) > ctx.frame {
                continue;
            }
            info.object_timestamp = 0;
        }
        if buildable
            && id == INVALID_ID
            && build_structure_with_dozer(list, ctx, player, plan, index)?
        {
            // Only build one building per delay loop.
            let frame_timer = ctx.ai_data.structure_seconds * LOGICFRAMES_PER_SECOND as f32;
            let money = ctx.players.players[player].money;
            let (poor, wealthy) = (ctx.ai_data.resources_poor, ctx.ai_data.resources_wealthy);
            let timer = if money < poor as u32 {
                (frame_timer as i32) as f32 / ctx.ai_data.structures_poor_mod
            } else if money > wealthy as u32 {
                (frame_timer as i32) as f32 / ctx.ai_data.structures_wealthy_mod
            } else {
                frame_timer
            };
            let info = &mut ctx.players.players[player].build_list[index];
            if info.num_rebuilds > 0 {
                info.num_rebuilds -= 1;
            }
            let ai = ai_player(ctx, player);
            ai.ready_to_build_structure = false;
            ai.structure_timer = timer as i32;
            break;
        }
    }
    Ok(())
}

/// `AIPlayer::buildStructureWithDozer`: with a dozer and the money, and
/// no enemy in the way, the structure goes where the entry says, or, if
/// it cannot, at the first spot found wiggling out around it (farther and
/// more coarsely for a skirmish player), or failing that where it says
/// anyway. The dozer teleports there if it has no path. The original's
/// quirk of not stopping at a legal spot found by the second try on a line
/// (the next try overwrites it) is kept. The rally point stays, as the
/// original never applies the entry's offset. Returns whether it was
/// started.
pub(crate) fn build_structure_with_dozer(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    plan: usize,
    index: usize,
) -> io::Result<bool> {
    let info = &ctx.players.players[player].build_list[index];
    let (location, angle) = (info.location, info.angle);
    let Some(dozer) = find_dozer(list, ctx, player, location)? else {
        return Ok(false);
    };
    if i64::from(ctx.players.players[player].money)
        < i64::from(calc_cost_to_build(ctx, player, plan))
    {
        return Ok(false);
    }
    let mut pos = location;
    pos[2] += ground_height(ctx.terrain, pos[0], pos[1]);
    if ai_module(list, dozer).is_none() {
        return Ok(false);
    }
    let legal = |list: &ObjectList, ctx: &NewObjectContext<'_>, at: [f32; 3], options: u32| {
        is_location_legal_to_build(list, ctx, at, plan, angle, options, dozer, player)
    };
    if !legal(list, ctx, pos, NO_ENEMY_OBJECT_OVERLAP)? {
        return Ok(false);
    }
    const FULL: u32 = CLEAR_PATH | TERRAIN_RESTRICTIONS | NO_OBJECT_OVERLAP;
    if !legal(list, ctx, pos, FULL)? {
        let skirmish = ctx.players.players[player]
            .ai
            .as_ref()
            .is_some_and(|ai| ai.kind == AiKind::Skirmish);
        let limit = if skirmish { 120.0 } else { 10.0 } * PATHFIND_CELL_SIZE_F;
        let mut valid = false;
        let mut new_pos = pos;
        let mut pos_offset = 0.0;
        while pos_offset < limit {
            if skirmish {
                pos_offset += 2.0 * PATHFIND_CELL_SIZE_F;
            }
            let offset = pos_offset / 2.0;
            let y_pos = pos[1] - offset;
            let mut x_pos = pos[0] - offset;
            while x_pos <= pos[0] + offset {
                if skirmish {
                    x_pos += PATHFIND_CELL_SIZE_F;
                }
                new_pos[0] = x_pos;
                new_pos[1] = y_pos;
                valid = legal(list, ctx, new_pos, FULL)?;
                if valid {
                    break;
                }
                new_pos[1] = y_pos + pos_offset;
                valid = legal(list, ctx, new_pos, FULL)?;
                x_pos += PATHFIND_CELL_SIZE_F;
            }
            if valid {
                break;
            }
            let x_pos = pos[0] - offset;
            let mut y_pos = pos[1] - offset;
            while y_pos <= pos[1] + offset {
                if skirmish {
                    y_pos += PATHFIND_CELL_SIZE_F;
                }
                new_pos[0] = x_pos;
                new_pos[1] = y_pos;
                valid = legal(list, ctx, new_pos, FULL)?;
                if valid {
                    break;
                }
                new_pos[0] = x_pos + pos_offset;
                valid = legal(list, ctx, new_pos, FULL)?;
                y_pos += PATHFIND_CELL_SIZE_F;
            }
            if valid {
                break;
            }
            pos_offset += 2.0 * PATHFIND_CELL_SIZE_F;
        }
        if valid {
            pos = new_pos;
        } else if !legal(list, ctx, pos, NO_ENEMY_OBJECT_OVERLAP)? {
            return Ok(false);
        }
    }
    let module = ai_module(list, dozer).expect("a dozer's AI");
    let ModuleState::Ai(state) = &list.objects[dozer].modules[module].state else {
        return Ok(false);
    };
    let surfaces = state.locomotor_set.valid_surfaces;
    if !client_safe_quick_does_path_exist(list, ctx, surfaces, list.objects[dozer].position, pos)? {
        set_position(list, ctx, dozer, pos)?;
    }
    let Some(made) = build_object_now_with_dozer(list, ctx, player, dozer, plan, pos, angle)?
    else {
        return Ok(false);
    };
    let id = list.objects[made].id;
    let frame = ctx.frame;
    let info = &mut ctx.players.players[player].build_list[index];
    info.object_id = id;
    info.object_timestamp = frame + 1;
    info.under_construction = true;
    Ok(true)
}

/// `BuildAssistant::buildObjectNow` with a dozer: it must be able to make
/// the thing (a computer player ignores whether what it moved moved), and
/// stops what it does to construct it. A line build is made at once
/// instead: one object at the spot, the dozer its producer. The separate
/// multi-object `buildObjectLineNow` is not used here.
fn build_object_now_with_dozer(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    dozer: usize,
    plan: usize,
    pos: [f32; 3],
    angle: f32,
) -> io::Result<Option<usize>> {
    build_object_now_with_constructor(list, ctx, Some(dozer), player, plan, pos, angle)
}

/// `aiIdle` from the AI: the dead do not listen, and a computer player's
/// sleeping units ignore it; others enter the idle state anew, drawing
/// the sleep offset, stopping a move. Other states are not ported, and
/// nothing that builds has riders to tell.
pub(crate) fn ai_idle(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    ai_idle_from(list, ctx, object, CommandSource::Ai)
}

/// `aiIdle`, from whoever commands it.
pub(crate) fn ai_idle_from(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    source: CommandSource,
) -> io::Result<()> {
    let computer = {
        let player = controlling_player(list, ctx, object);
        ctx.players.players[player].ai.is_some()
    };
    let module = list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)));
    let Some(module) = module else {
        return Ok(());
    };
    // `AssaultTransportAIUpdate::aiDoCommand`'s `AICMD_IDLE` from outside
    // the AI, before the base dispatch: forget the target, call every
    // outside member back in, and reset.
    let assault = match &list.objects[object].modules[module].state {
        ModuleState::Ai(state) => state.assault_transport.is_some(),
        _ => false,
    };
    if assault && source != CommandSource::Ai {
        crate::ai::retrieve_assault_members(list, ctx, object, module)?;
        if let ModuleState::Ai(state) = &mut list.objects[object].modules[module].state {
            state.assault_transport = Some(Default::default());
        }
    }
    let o = &mut list.objects[object];
    let dead = o.effectively_dead;
    let ModuleState::Ai(state) = &mut o.modules[module].state else {
        unreachable!("an AI module");
    };
    if dead || (computer && state.attitude == AI_SLEEP) {
        return Ok(());
    }
    let command = crate::module::AiCommand::Idle;
    if crate::ai::jet::intercept_command(list, ctx, object, module, command, source)? {
        return Ok(());
    }
    // `ChinookAIUpdate::privateIdle` first idles its contain's
    // `friend_getRider` (an Overlord-style container's first rider, a
    // Helix's portable structure), then extends `SupplyTruckAIUpdate`'s and
    // `AIUpdateInterface`'s, whose contain loop idles that rider again
    // (`ChinookAIUpdate.cpp:1403-1421`).
    let chinook = match &list.objects[object].modules[module].state {
        ModuleState::Ai(state) => state.chinook.is_some(),
        _ => false,
    };
    if chinook {
        if let Some(rider) = crate::properties::first_contained_rider(list, ctx, object) {
            if crate::pathfind::ai_module(list, rider).is_some() {
                ai_idle_from(list, ctx, rider, source)?;
            }
        }
    }
    // `privateIdle` leaves a projectile alone.
    if crate::game_logic::is_kind_of(
        &ctx.things.templates[list.objects[object].template],
        "PROJECTILE",
    ) {
        return Ok(());
    }
    crate::ai::moving::exit_state_to_clear(list, ctx, object, module)?;
    // `privateIdle` calls `clear()` and then `setState(AI_IDLE)`; the port's
    // `exit_state_to_clear` leaves a current Busy state alone, so set it
    // here (`reference/ea-AIUpdate.cpp:3091-3098`). `clear()`'s
    // `internalClear` forgets the goal object and zeroes the goal position
    // (`reference/ea-StateMachine.cpp:333-338`), which a mob member's
    // catch-up later compares with its nexus's goal.
    if let ModuleState::Ai(state) = &mut list.objects[object].modules[module].state {
        if let Some(machine) = state.machine.as_mut() {
            machine.state = crate::module::AiStateId::Idle;
            machine.goal_object = crate::object::INVALID_ID;
            machine.goal_position = [0.0; 3];
        }
    }
    let ModuleState::Ai(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    state.reset_next_mood_check_time(ctx.frame, ctx.force_idle_frames);
    state.last_command_source = source;
    if let Some(machine) = state.machine.as_mut() {
        machine.sleep_till = 0;
        machine.goal_path.clear();
        machine.idle_inited = true;
        machine.idle_initial_sleep_offset =
            ctx.random.inclusive_i32(0, IDLE_COUNTDOWN_DELAY) as u16;
    }
    // `privateIdle` clears the machine and then `setState(AI_IDLE)`
    // (`reference/ea-AIUpdate.cpp:3091-3116`). Even an already-idle unit
    // therefore reaches `AIStateMachine::setState` with a different old id,
    // and `friend_notifyStateMachineChanged` wakes it
    // (`reference/ea-AIStates.cpp:1050-1060`,
    // `reference/ea-AIUpdate.cpp:999-1002`). The port's `AiStateId` stays
    // idle here, so wake explicitly to keep the same observable sleep.
    crate::ai::moving::wake_up_now(list, ctx, object, module);
    // `privateIdle`'s contain loop: each contained object with an AI, a
    // combat bike's rider among them, is told `aiIdle` from the same source
    // (`reference/ea-AIUpdate.cpp:3100-3114`).
    for rider in crate::ai::group::rider_list(list, ctx, object) {
        if crate::pathfind::ai_module(list, rider).is_some() {
            ai_idle_from(list, ctx, rider, source)?;
        }
    }
    Ok(())
}

/// `DozerAIUpdate::construct` and `WorkerAIUpdate::construct`: a human
/// player's builder must be able to make the thing at a legal, revealed
/// site, a computer's worker needs only a clear path and no overlap, a
/// computer's dozer cheats past every check, and a rebuild from any
/// player's hole skips them all; a refused build makes nothing (`None`),
/// the builder already idled by the caller. The object is made under
/// construction, its builder pays unless this is a rebuild, the ground
/// flattens beneath it and it rests on that, with its pathfinding
/// footprint. It starts at no percent and one hit point, and the builder
/// takes the task of it. A rebuild also carries
/// `OBJECT_STATUS_RECONSTRUCTING` and costs nothing (`isRebuild` skips
/// `Money::withdraw`). Its model conditions are the client's.
#[allow(clippy::too_many_arguments)]
pub(crate) fn construct(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    dozer: usize,
    plan: usize,
    pos: [f32; 3],
    angle: f32,
    is_rebuild: bool,
) -> io::Result<Option<usize>> {
    // `if( isRebuild == FALSE )`: a computer's dozer just builds, a
    // computer's worker needs a clear path and no overlap, and a human's
    // builder must be able to make the thing (`canMakeUnit`) at a legal,
    // revealed site (`DozerAIUpdate.cpp:1656-1686`,
    // `WorkerAIUpdate.cpp:357-392`). The builder is passed, the player not.
    if !is_rebuild {
        use crate::build_assistant::SHROUD_REVEALED;
        let computer =
            ctx.players.players[player].player_type == crate::player::PlayerType::Computer;
        if computer {
            let worker = ai_module(list, dozer)
                .is_some_and(|m| crate::ai::dozer::is_worker_ai(list, ctx, dozer, m));
            if worker
                && !is_location_legal_to_build(
                    list,
                    ctx,
                    pos,
                    plan,
                    angle,
                    CLEAR_PATH | NO_OBJECT_OVERLAP,
                    dozer,
                    None,
                )?
            {
                return Ok(None);
            }
        } else {
            if !can_make_unit(list, ctx, dozer, plan) {
                return Ok(None);
            }
            if !is_location_legal_to_build(
                list,
                ctx,
                pos,
                plan,
                angle,
                TERRAIN_RESTRICTIONS | CLEAR_PATH | NO_OBJECT_OVERLAP | SHROUD_REVEALED,
                dozer,
                None,
            )? {
                return Ok(None);
            }
        }
    }
    let team = ctx.players.players[player].default_team;
    let status = OBJECT_STATUS_UNDER_CONSTRUCTION
        | if is_rebuild {
            OBJECT_STATUS_RECONSTRUCTING
        } else {
            0
        };
    let made = new_object(list, ctx, plan, team, status)?;
    let dozer_id = list.objects[dozer].id;
    list.objects[made].producer = dozer_id;
    list.objects[made].builder = dozer_id;
    // `WorkerAIUpdate::construct` calls `exitingSupplyTruckState` here: a
    // worker acting as a supply truck idles (drawing its idle state's sleep
    // offset) and acts as a dozer before `newTask` looks for where to work.
    if let Some(module) = ai_module(list, dozer) {
        crate::ai::supply::worker_new_task_acts_as_dozer(list, ctx, dozer, module)?;
    }
    if !is_rebuild {
        // `Money::withdraw`: no more than there is.
        let cost = calc_cost_to_build(ctx, player, plan);
        let money = &mut ctx.players.players[player].money;
        *money -= (cost.max(0) as u32).min(*money);
    }
    set_position(list, ctx, made, pos)?;
    set_orientation(list, ctx, made, angle)?;
    if let Some(terrain) = ctx.terrain {
        terrain.flatten_terrain(&list.objects[made].geometry, pos, angle)?;
    }
    let adjusted = [pos[0], pos[1], ground_height(ctx.terrain, pos[0], pos[1])];
    set_position(list, ctx, made, adjusted)?;
    add_object_to_pathfind_map(list, ctx, made);
    list.objects[made].construction_percent = 0.0;
    let thing = &ctx.things.templates[plan];
    let health = crate::body::health(&list.objects[made]);
    // One hit point is not rubble.
    let _ = crate::body::internal_change_health(
        &mut list.objects[made],
        thing,
        &ctx.body,
        -health + 1.0,
    );
    new_build_task(list, ctx, dozer, made)?;
    Ok(Some(made))
}

/// `DozerAIUpdate::findGoodBuildOrRepairPosition`: the closest spot from
/// the dozer to the target, biased towards the dozer's side, and whether
/// the partition found one. No stock dozer flies, so the search keeps near
/// the target's height.
fn find_good_build_or_repair_position(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    dozer: usize,
    target: usize,
) -> io::Result<([f32; 3], bool)> {
    /// `MAX_Z_DELTA`.
    const MAX_Z_DELTA: f32 = 10.0;
    let ours = list.objects[dozer].position;
    let theirs = list.objects[target].position;
    let v = [
        ours[0] - theirs[0],
        ours[1] - theirs[1],
        ours[2] - theirs[2],
    ];
    let scale = {
        // Vector3::Normalize.
        let len2 = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
        if len2 != 0.0 {
            iron_dunes_core::fast_math::inv_sqrt(len2)
        } else {
            1.0
        }
    };
    let radius = list.objects[target].geometry.major_radius / 2.0;
    let working = [
        theirs[0] + v[0] * scale * radius,
        theirs[1] + v[1] * scale * radius,
        theirs[2] + v[2] * scale * radius,
    ];
    let found = find_position_around(list, ctx, working, 100.0, MAX_Z_DELTA, Some(dozer))?;
    Ok((found.unwrap_or(working), found.is_some()))
}

/// `DozerAIUpdate::findGoodBuildOrRepairPositionAndTarget`: a bridge with a
/// `BridgeBehavior` is worked on at one of its towers, the nearest tower,
/// by the spot found for it, whose quick path the dozer has. A bridge
/// without the behavior, or any other target, is its own target at the
/// good position. No tower reachable is none, and the caller starts no
/// task (the original's `DEBUG_CRASH` for it is not modelled).
fn find_good_build_or_repair_position_and_target(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    dozer: usize,
    target: usize,
) -> io::Result<Option<(usize, [f32; 3])>> {
    if is_kind_of(
        &ctx.things.templates[list.objects[target].template],
        "BRIDGE",
    ) {
        let towers = list.objects[target]
            .modules
            .iter()
            .find_map(|module| match module.state {
                ModuleState::Bridge { towers, .. } => Some(towers),
                _ => None,
            });
        if let Some(towers) = towers {
            let module = ai_module(list, dozer).expect("a dozer's AI");
            let ModuleState::Ai(state) = &list.objects[dozer].modules[module].state else {
                unreachable!("an AI module");
            };
            let surfaces = state.locomotor_set.valid_surfaces;
            let me = list.objects[dozer].position;
            let mut best: Option<(usize, [f32; 3], f32)> = None;
            for id in towers {
                let Some(tower) = list.find(id) else {
                    continue;
                };
                let (position, found) =
                    find_good_build_or_repair_position(list, ctx, dozer, tower)?;
                // `isPathAvailable` is the quick path check against the
                // found spot, not the tower's often-cliff-bound position.
                if !found || !client_safe_quick_does_path_exist(list, ctx, surfaces, me, position)?
                {
                    continue;
                }
                let distance = (me[0] - position[0]) * (me[0] - position[0])
                    + (me[1] - position[1]) * (me[1] - position[1]);
                if best.is_none_or(|(_, _, best)| distance < best) {
                    best = Some((tower, position, distance));
                }
            }
            if let Some((tower, position, _)) = best {
                return Ok(Some((tower, position)));
            }
            return Ok(None);
        }
    }
    let (position, _) = find_good_build_or_repair_position(list, ctx, dozer, target)?;
    Ok(Some((target, position)))
}

/// `WorkerAIUpdate::newTask`: a worker given a dozing order stops wanting
/// the supply dock it last remembered.
fn clear_worker_preferred_dock(list: &mut ObjectList, dozer: usize) {
    let Some(module) = ai_module(list, dozer) else {
        return;
    };
    let ModuleState::Ai(state) = &mut list.objects[dozer].modules[module].state else {
        return;
    };
    if state.supply_truck.is_some() {
        state.preferred_dock = INVALID_ID;
    }
}

/// `DozerAIUpdate::newTask(DOZER_TASK_BUILD)` and the worker's: it works at
/// the good position it finds and becomes the target's builder. A dozer
/// ends five cells farther from the target; a worker stays where it
/// worked. A task it had is cancelled, and its idle state starts anew.
/// A bridge with a `BridgeBehavior` is built at its nearest reachable
/// tower, as [`find_good_build_or_repair_position_and_target`] says.
pub(crate) fn new_build_task(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    dozer: usize,
    target: usize,
) -> io::Result<()> {
    clear_worker_preferred_dock(list, dozer);
    crate::ai::dozer::cancel_build_task(list, ctx, dozer)?;
    let Some((target, position)) =
        find_good_build_or_repair_position_and_target(list, ctx, dozer, target)?
    else {
        return Ok(());
    };
    let dozer_id = list.objects[dozer].id;
    list.objects[target].builder = dozer_id;
    let target_id = list.objects[target].id;
    // Move away from the dock point at the end of the build (Coord3D's
    // normalize), which a worker does not.
    let theirs = list.objects[target].position;
    let mut end = [position[0] - theirs[0], position[1] - theirs[1]];
    let len = (end[0] * end[0] + end[1] * end[1]).sqrt();
    if len != 0.0 {
        end = [end[0] / len, end[1] / len];
    }
    let now = ctx.frame;
    let module = ai_module(list, dozer).expect("a dozer's AI");
    let o = &mut list.objects[dozer];
    let ModuleState::Ai(state) = &mut o.modules[module].state else {
        unreachable!("an AI module");
    };
    let worker = state.supply_truck.is_some();
    let dock_end = if worker {
        position
    } else {
        [
            position[0] + end[0] * 5.0 * PATHFIND_CELL_SIZE_F,
            position[1] + end[1] * 5.0 * PATHFIND_CELL_SIZE_F,
            position[2],
        ]
    };
    let idle = state.dozer.as_mut().expect("a dozer's primary machine");
    idle.build_task = Some(DozerBuildTask {
        target: target_id,
        order_frame: now,
        dock_start: position,
        dock_action: position,
        dock_end,
    });
    // resetToDefaultState: the current state's onExit, then the idle
    // state's onEnter and its transitions.
    idle.primary = crate::module::DozerPrimary::Idle;
    idle.goal = INVALID_ID;
    if idle.is_marked_as_idle {
        idle.idle_player_number = -1;
    }
    idle.is_marked_as_idle = false;
    idle.idle_too_long_timestamp = now;
    set_weapon_set_flag(
        list,
        ctx,
        dozer,
        crate::module::WEAPONSET_MINE_CLEARING_DETAIL,
    );
    crate::ai::dozer::check_idle_transitions(list, dozer, module);
    crate::ai::supply::worker_new_task_acts_as_dozer(list, ctx, dozer, module)
}

/// `DozerAIUpdate::newTask(DOZER_TASK_REPAIR)` and the worker's: the same
/// dock points as a build, but the dozer does not become the target's
/// builder, and a worker has no end point. A repair task it had is
/// cancelled, and its idle state starts anew.
pub(crate) fn new_repair_task(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    dozer: usize,
    target: usize,
) -> io::Result<()> {
    clear_worker_preferred_dock(list, dozer);
    crate::ai::dozer::cancel_repair_task(list, ctx, dozer)?;
    let Some((target, position)) =
        find_good_build_or_repair_position_and_target(list, ctx, dozer, target)?
    else {
        return Ok(());
    };
    let target_id = list.objects[target].id;
    let theirs = list.objects[target].position;
    let mut end = [position[0] - theirs[0], position[1] - theirs[1]];
    let len = (end[0] * end[0] + end[1] * end[1]).sqrt();
    if len != 0.0 {
        end = [end[0] / len, end[1] / len];
    }
    let now = ctx.frame;
    let module = ai_module(list, dozer).expect("a dozer's AI");
    let o = &mut list.objects[dozer];
    let ModuleState::Ai(state) = &mut o.modules[module].state else {
        unreachable!("an AI module");
    };
    let worker = state.supply_truck.is_some();
    let dock_end = if worker {
        position
    } else {
        [
            position[0] + end[0] * 5.0 * PATHFIND_CELL_SIZE_F,
            position[1] + end[1] * 5.0 * PATHFIND_CELL_SIZE_F,
            position[2],
        ]
    };
    let idle = state.dozer.as_mut().expect("a dozer's primary machine");
    idle.repair_task = Some(DozerRepairTask {
        target: target_id,
        order_frame: now,
        dock_start: position,
        dock_action: position,
        dock_end,
    });
    // resetToDefaultState: the current state's onExit, then the idle
    // state's onEnter and its transitions.
    idle.primary = crate::module::DozerPrimary::Idle;
    idle.goal = INVALID_ID;
    if idle.is_marked_as_idle {
        idle.idle_player_number = -1;
    }
    idle.is_marked_as_idle = false;
    idle.idle_too_long_timestamp = now;
    set_weapon_set_flag(
        list,
        ctx,
        dozer,
        crate::module::WEAPONSET_MINE_CLEARING_DETAIL,
    );
    crate::ai::dozer::check_idle_transitions(list, dozer, module);
    crate::ai::supply::worker_new_task_acts_as_dozer(list, ctx, dozer, module)
}

/// `DozerAIUpdate::canAcceptNewRepair`: a dozer already working on this
/// same object refuses another repair order to it; any other current task
/// places no restriction.
fn can_accept_new_repair(list: &ObjectList, dozer: usize, target: usize) -> bool {
    let Some(module) = ai_module(list, dozer) else {
        return false;
    };
    let ModuleState::Ai(state) = &list.objects[dozer].modules[module].state else {
        return false;
    };
    let Some(d) = state.dozer.as_ref() else {
        return false;
    };
    if !matches!(d.primary, crate::module::DozerPrimary::Repair(_)) {
        return true;
    }
    d.repair_task
        .as_ref()
        .is_none_or(|task| task.target != list.objects[target].id)
}

/// `Object::getSoleHealingBenefactor`: who may heal it exclusively, invalid
/// once that benefactor's window has passed.
pub(crate) fn get_sole_healing_benefactor(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> ObjectId {
    let o = &list.objects[object];
    if ctx.frame > o.sole_healing_benefactor_expiration_frame {
        INVALID_ID
    } else {
        o.sole_healing_benefactor
    }
}

/// `DozerAIUpdate::privateRepair` and the worker's: a repair already under
/// way for the same target, an unreparable target, or another object's
/// sole healing benefactor is refused; otherwise the repair task starts.
/// This is `aiRepair`'s work for the idle dozer, which issues it as
/// `CMD_FROM_AI`.
pub(crate) fn private_repair(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    dozer: usize,
    target: usize,
) -> io::Result<()> {
    // `DozerAIUpdate::aiDoCommand`'s `AICMD_REPAIR`: with no current task
    // the dozer enters idle first, so it can respond at once
    // (`reference/ea-DozerAIUpdate.cpp:2378-2387`). That idle `onEnter`
    // draws the sleep offset before `newTask` draws the repair position
    // (`reference/ea-AIStates.cpp:1328-1335`,
    // `reference/ea-DozerAIUpdate.cpp:1990-1999`).
    if let Some(module) = ai_module(list, dozer) {
        let has_dozer = matches!(
            &list.objects[dozer].modules[module].state,
            ModuleState::Ai(state) if state.dozer.is_some()
        );
        if has_dozer && !crate::ai::dozer::has_current_task(list, dozer, module) {
            ai_idle(list, ctx, dozer)?;
        }
    }
    if !can_accept_new_repair(list, dozer, target) {
        return Ok(());
    }
    if !crate::ai::dozer::can_repair_object(list, ctx, dozer, target) {
        return Ok(());
    }
    let current = get_sole_healing_benefactor(list, ctx, target);
    let id = list.objects[dozer].id;
    if current != INVALID_ID && current != id {
        return Ok(());
    }
    new_repair_task(list, ctx, dozer, target)
}

/// `AIPlayer::onStructureProduced`, for a player with an AI: its delays
/// end, and the building its build list was waiting for takes the list's
/// name, health and sellability, stops being under construction and, as
/// a supply center, wants gatherers. A completed building no entry names
/// directly is instead matched to the first equivalent entry whose live
/// rebuild hole reconstructed it.
pub(crate) fn on_structure_produced(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    building: usize,
) -> io::Result<()> {
    let Some(ai) = ctx.players.players[player].ai.as_mut() else {
        return Ok(());
    };
    ai.team_delay = 0;
    ai.build_delay = 0;
    let id = list.objects[building].id;
    let index = ctx.players.players[player]
        .build_list
        .iter()
        .position(|info| info.object_id == id);
    let Some(index) = index else {
        // Not a structure this list was building directly: it may be the
        // replacement a live rebuild hole reconstructed for one of the
        // entries. Find the first entry of the same kind whose hole names
        // the completed building, and point that entry at it. The direct
        // match's property, status and upgrade work does not run.
        let template = list.objects[building].template;
        let found =
            ctx.players.players[player]
                .build_list
                .iter()
                .position(|info| {
                    if info.object_id == INVALID_ID {
                        return false;
                    }
                    let Some(plan) = ctx.things.find_index(&info.template_name) else {
                        return false;
                    };
                    if !is_equivalent_to(ctx, plan, template) {
                        return false;
                    }
                    let Some(object) = list.find(info.object_id) else {
                        return false;
                    };
                    if !is_kind_of(
                        &ctx.things.templates[list.objects[object].template],
                        "REBUILD_HOLE",
                    ) {
                        return false;
                    }
                    let reconstructing = list.objects[object].modules.iter().find_map(|m| match &m
                        .state
                    {
                        ModuleState::RebuildHole(hole) => Some(hole.reconstructing_id),
                        _ => None,
                    });
                    reconstructing == Some(id)
                });
        if let Some(index) = found {
            ctx.players.players[player].build_list[index].object_id = id;
        }
        return Ok(());
    };
    let info = &mut ctx.players.players[player].build_list[index];
    info.under_construction = false;
    let script = info.script.clone();
    let values = [
        (
            b"objectName".as_slice(),
            DictValue::AsciiString(info.building_name.clone()),
        ),
        (
            b"objectScriptAttachment".as_slice(),
            DictValue::AsciiString(info.script.clone()),
        ),
        (
            b"objectInitialHealth".as_slice(),
            DictValue::Int(info.health),
        ),
        (
            b"objectUnsellable".as_slice(),
            DictValue::Bool(info.unsellable),
        ),
    ];
    let mut properties = Dict::default();
    for (key, value) in values {
        properties.set(ctx.name_keys.name_to_key(key), value);
    }
    update_obj_values_from_map_properties(list, building, &properties, ctx)?;
    list.objects[building].status &=
        !(OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_RECONSTRUCTING);
    update_upgrade_modules(list, building, ctx)?;
    crate::script_engine::add_object_to_cache(list, building);
    crate::script_engine::run_object_script(list, ctx, &script, building)?;
    check_for_supply_center(list, ctx, player, index, building);
    Ok(())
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

/// `AIPlayer::findDozer`: of the player's dozers (with a dozer AI), the
/// closest idle one to the place, in the object list's order, or failing
/// an idle one the first one doing something other than building, which
/// is skipped. The bridge queue's reserved repair dozer is neither taken
/// nor counted, so a dozer busy building still has one queued. A worker
/// ferrying supplies or forced to want them is left alone. With no dozer
/// at all, the player queues one.
pub(crate) fn find_dozer(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    location: [f32; 3],
) -> io::Result<Option<usize>> {
    let repair_dozer = ctx.players.players[player]
        .ai
        .as_ref()
        .map_or(INVALID_ID, |ai| ai.repair_dozer);
    let mut closest: Option<(usize, f32)> = None;
    let mut busy: Option<usize> = None;
    let mut need_dozer = true;
    let slots: Vec<usize> = list.slots().collect();
    for object in slots.into_iter().rev() {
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
        let Some(d) = state.dozer.as_ref() else {
            continue;
        };
        if state.supply_truck.is_some()
            && (crate::ai::supply::is_currently_ferrying_supplies(state.supply_truck)
                || state.force_wanting)
        {
            continue;
        }
        if list.objects[object].id == repair_dozer {
            // Don't steal the repair dozer: it neither clears `need_dozer`
            // nor becomes the busy fallback.
            continue;
        }
        need_dozer = false;
        if d.build_task.is_some() {
            continue;
        }
        if d.repair_task.is_some() {
            // It is doing something: only a fallback if no dozer is idle.
            busy.get_or_insert(object);
            continue;
        }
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
    Ok(closest.map(|(object, _)| object).or(busy))
}

/// `AIPlayer::queueDozer`: unless a dozer is in the queue, with units
/// allowed for the moment, the newest template of a dozer some factory on
/// the list can make goes at the head of the queue, for the default team,
/// and the team delay restarts. The order holds no factory unless the
/// factory can start it now (it might lack the money).
pub(crate) fn queue_dozer(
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
        start_training(list, ctx, player, &mut order, true);
        let ai = ai_player(ctx, player);
        ai.team_build_queue.insert(
            0,
            TeamInQueue {
                work_orders: vec![order],
                priority_build: true,
                frame_started,
                team,
                ..TeamInQueue::default()
            },
        );
        ai.team_delay = 0;
    }
    ctx.players.players[player].can_build_units = can_build_units;
    Ok(())
}

/// `AIPlayer::startTraining`, a busy factory being fine if the order says so:
/// the factory queues the unit (`BuildAssistant::canMakeUnit`: the player
/// can make it, its queue has room and the player the money), and only then
/// does the order bind to that factory so a refused one is retried.
pub(crate) fn start_training(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    order: &mut WorkOrder,
    busy_ok: bool,
) {
    let Some(factory) = find_factory(list, ctx, player, order.thing, busy_ok) else {
        return;
    };
    if production(list, ctx, factory).is_none() {
        return;
    }
    // `pu->queueCreateUnit(order->m_thing, pu->requestUniqueUnitID())`: the
    // id is requested even when the queue refuses.
    let id = request_unique_unit_id(list, ctx, factory);
    if queue_create_unit(list, ctx, factory, order.thing, id) {
        order.factory = list.objects[factory].id;
    }
}

/// `AIPlayer::findFactory`: the first finished, unsold factory on the
/// build list that can make the unit and is not busy, or if busy ones are
/// fine, the last one that is. A factory the player has lost (captured)
/// has its entry's object cleared, leaving the timestamp as it was
/// (`reference/ea-AIPlayer.cpp:1419-1423`), so `processBaseBuilding` later
/// sees an entry that was never destroyed and need not wait out the
/// rebuild delay. The walk stops at the first idle factory, so entries
/// after it are not looked at.
pub(crate) fn find_factory(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    thing: usize,
    busy_ok: bool,
) -> Option<usize> {
    let mut busy_factory = None;
    for index in 0..ctx.players.players[player].build_list.len() {
        let Some(factory) = list.find(ctx.players.players[player].build_list[index].object_id)
        else {
            continue;
        };
        if controlling_player(list, ctx, factory) != player {
            ctx.players.players[player].build_list[index].object_id = INVALID_ID;
            continue;
        }
        let status = list.objects[factory].status;
        if status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_SOLD) != 0 {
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
pub(crate) fn is_possible_to_make_unit(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    builder: usize,
    thing: usize,
) -> bool {
    let found = crate::command_button::command_buttons_of(list, ctx, builder)
        .into_iter()
        .filter_map(|b| {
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

/// `BuildAssistant::canMakeUnit(builder, what) == CANMAKE_OK`
/// (`BuildAssistant.cpp:1303-1349`) for a builder without a
/// `ProductionUpdate`, as the dozers and workers that construct are: a
/// builder scripts have disabled or unpowered makes nothing; the player
/// must be able to make the thing from a button here
/// (`isPossibleToMakeUnit`, whose `Player::canBuild` includes the
/// `canBuildMoreOfType` limit that `canMakeUnit` asks first), and must
/// have the money.
pub(crate) fn can_make_unit(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    builder: usize,
    what: usize,
) -> bool {
    let script_status = list.objects[builder].script_status;
    if script_status
        & (crate::properties::OBJECT_STATUS_SCRIPT_DISABLED
            | crate::properties::OBJECT_STATUS_SCRIPT_UNPOWERED)
        != 0
    {
        return false;
    }
    if !is_possible_to_make_unit(list, ctx, builder, what) {
        return false;
    }
    // The special-power construction button and `canQueueCreateUnit`
    // belong to a `ProductionUpdate`, which no constructor has.
    let player = controlling_player(list, ctx, builder);
    i64::from(calc_cost_to_build(ctx, player, what)) <= i64::from(ctx.players.players[player].money)
}

/// `AIPlayer::buildUpgrade`: a player upgrade the player neither has nor is
/// making, and can pay for, is queued at the first thing of its build list
/// finished and not sold that has a button for it and will take it.
pub fn build_upgrade(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    name: &[u8],
) -> io::Result<()> {
    if ctx.players.players[player].ai.is_none() {
        return Ok(());
    }
    let key = ctx.name_keys.name_to_key(name);
    let Some(upgrade) = ctx
        .upgrades
        .templates
        .iter()
        .rposition(|u| u.name_key == key)
    else {
        return Ok(());
    };
    let template = &ctx.upgrades.templates[upgrade];
    if template.upgrade_type == UPGRADE_TYPE_OBJECT {
        return Ok(());
    }
    let (mask, cost) = (template_mask(template), template.cost);
    let p = &ctx.players.players[player];
    if p.upgrades_in_progress & mask == mask
        || p.upgrades_completed & mask == mask
        || i64::from(p.money) < i64::from(cost)
    {
        return Ok(());
    }
    let factories: Vec<_> = p.build_list.iter().map(|info| info.object_id).collect();
    for id in factories {
        let Some(factory) = list.find(id) else {
            continue;
        };
        if list.objects[factory].status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_SOLD)
            != 0
            || !crate::command_button::can_produce_upgrade(list, ctx, factory, upgrade)
            || crate::production::production_module(list, ctx, factory).is_none()
        {
            continue;
        }
        if crate::production::queue_upgrade(list, ctx, factory, upgrade)? {
            return Ok(());
        }
    }
    Ok(())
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
    let buildable = list
        .buildable_overrides
        .get(&plan)
        .copied()
        .unwrap_or(thing.buildable);
    match BUILDABLE_STATUS_NAMES[usize::from(buildable)] {
        "No" => return false,
        "Ignore_Prerequisites" => return true,
        "Only_By_AI" if p.ai.is_none() => return false,
        _ => {}
    }
    let mine = || {
        list.slots()
            .filter(|&i| list.is_live(i) && controlling_player(list, ctx, i) == player)
    };
    // `ProductionPrerequisite::isSatisfied` counts through
    // `Player::countObjectsByThingTemplate` with its default
    // `ignoreUnderConstruction = TRUE`, so a scaffold does not satisfy a
    // prerequisite (`reference/ea-ProductionPrerequisite.cpp:108-117,155-191`;
    // `reference/ea-Player.h:449`). `canBuildMoreOfType` counts scaffolds,
    // so the limit check below keeps using `mine()`.
    let completed =
        || mine().filter(|&i| list.objects[i].status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0);
    let satisfied = thing.prerequisites.iter().all(|pre| {
        pre.sciences.iter().all(|&s| p.has_science(s))
            && (pre.units.is_empty()
                || pre.units.iter().any(|name| {
                    ctx.things.find_index(name).is_some_and(|unit| {
                        completed().any(|i| is_equivalent_to(ctx, list.objects[i].template, unit))
                    })
                }))
    });
    if !satisfied {
        return false;
    }
    // `canBuildMoreOfType` -> `ThingTemplate::getMaxSimultaneousOfType`
    // (`reference/ea-ThingTemplate.cpp:1466-1472`): a template flagged
    // `MaxSimultaneousDeterminedBySuperweaponRestriction` uses
    // `TheGameLogic->getSuperweaponRestriction()` instead of its own limit.
    let max = if thing.max_simultaneous_determined_by_superweapon_restriction {
        usize::from(list.superweapon_restriction)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::BodyGlobals;
    use crate::minefield::MinefieldGlobals;
    use crate::pathfind;
    use crate::player::{NewGameContext, PlayerList};
    use crate::team::TeamFactory;
    use iron_dunes_core::dict::{Dict, DictValue};
    use iron_dunes_core::random::Random;
    use iron_dunes_data::GameData;
    use iron_dunes_formats::ini::LoadType;
    use iron_dunes_map::sides::{SidesInfo, SidesList};

    const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  SideInfo America
    ResourceGatherersNormal = 3
  End
End
Object Depot
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
  End
  Behavior = SupplyCenterDockUpdate ModuleTag_Dock
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object DepotHole
  KindOf = STRUCTURE IMMOBILE REBUILD_HOLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Behavior = RebuildHoleBehavior ModuleTag_Rebuild
    WorkerObjectName = Dozer
    WorkerRespawnDelay = 100000
  End
End
Object Dozer
  KindOf = DOZER
  BuildCost = 300
  BuildTime = 0.1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
End
Object Prereq
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object NeedsPrereq
  KindOf = STRUCTURE
  Prerequisites
    Object = Prereq
  End
  BuildCost = 100
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Locomotor IdleLegs
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object IdleRanger
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Locomotor = SET_NORMAL IdleLegs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object InertEffect
  KindOf = IMMOBILE INERT NO_COLLIDE UNATTACKABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
  Geometry = Sphere
  GeometryIsSmall = Yes
  GeometryMajorRadius = 40
End
Object Wreck
  KindOf = IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
  Geometry = Sphere
  GeometryMajorRadius = 10
End
";

    fn build_entry(name: &[u8], object_id: ObjectId) -> BuildListInfo {
        BuildListInfo {
            building_name: b"AiBuilding".to_vec(),
            template_name: name.to_vec(),
            location: [100.0, 0.0, 0.0],
            num_rebuilds: 1,
            health: 50,
            object_id,
            under_construction: true,
            object_timestamp: 7,
            ..BuildListInfo::default()
        }
    }

    /// A three-player game with the AI's campaign player, no build list
    /// entries of its own, and an empty map.
    fn with_game<F>(f: F)
    where
        F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
    {
        let mut data = GameData::default();
        data.init_upgrade_center();
        data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
            .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let mut sides = SidesList::default();
        for (name, human) in [("", false), ("Human", true), ("Computer", false)] {
            let mut dict = Dict::default();
            let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
            set(b"playerName", DictValue::AsciiString(name.into()));
            set(b"playerIsHuman", DictValue::Bool(human));
            set(
                b"playerFaction",
                DictValue::AsciiString("FactionAmerica".into()),
            );
            sides.sides.push(SidesInfo {
                dict,
                ..SidesInfo::default()
            });
        }
        sides.validate_sides(&mut keys).unwrap();
        let mut players = PlayerList::new(&mut keys);
        let mut teams = TeamFactory::default();
        let mut game = NewGameContext {
            name_keys: &mut keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: 0,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &data.ranks,
            network: false,
            waypoints: &[],
        };
        players.new_game(&mut teams, &mut sides, &mut game).unwrap();
        let computer = players
            .players
            .iter()
            .position(|p| p.ai.is_some())
            .expect("a computer player");
        let mut list = ObjectList::default();
        let mut random = Random::new(1);
        let mut ctx = NewObjectContext {
            things: &data.things,
            locomotors: &data.locomotors,
            players: &mut players,
            teams: &mut teams,
            name_keys: &mut keys,
            random: &mut random,
            enable_repulsors: false,
            frame: 0,
            base_regen_health_percent_per_second: 0.0,
            force_idle_frames: 1000,
            base_value_per_supply_box: 100,
            max_tunnel_capacity: 10,
            upgrades: &data.upgrades,
            commands: &data.commands,
            ai_data: data.active_ai_data(),
            weapons: &data.weapons,
            ocls: &data.ocls,
            fx_lists: &data.fx_lists,
            crates: &data.crates,
            ranks: &data.ranks,
            special_powers: &data.special_powers,
            sciences: &data.sciences,
            armors: &data.armor,
            player_templates: &data.player_templates,
            body: BodyGlobals::new(&data.global_data),
            minefield: MinefieldGlobals::new(&data.global_data),
            terrain: None,
            art: None,
        };
        pathfind::new_map(&mut list, &ctx);
        new_map(&mut list, &mut ctx).unwrap();
        f(&mut list, &mut ctx, computer);
    }

    fn depot(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: Option<usize>) -> usize {
        let template = ctx.things.find_index(b"Depot").unwrap();
        new_object(list, ctx, template, team, 0).unwrap()
    }

    fn hole(
        list: &mut ObjectList,
        ctx: &mut NewObjectContext<'_>,
        team: Option<usize>,
        reconstructing_id: ObjectId,
    ) -> (usize, ObjectId) {
        let template = ctx.things.find_index(b"DepotHole").unwrap();
        let hole = new_object(list, ctx, template, team, 0).unwrap();
        let module = list.objects[hole]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::RebuildHole(_)))
            .expect("a RebuildHoleBehavior");
        let ModuleState::RebuildHole(state) = &mut list.objects[hole].modules[module].state else {
            unreachable!("a RebuildHoleBehavior");
        };
        state.reconstructing_id = reconstructing_id;
        (hole, list.objects[hole].id)
    }

    fn player_team(ctx: &NewObjectContext<'_>, player: usize) -> Option<usize> {
        ctx.players.players[player].default_team
    }

    /// `BuildAssistant::isRemovableForConstruction` returns FALSE for an
    /// INERT object before it asks whether the object is effectively dead
    /// (ea-BuildAssistant.cpp:1362-1378). ShockWave's
    /// `BunkerBusterExplosionEffectObject` is INERT and outlives its
    /// lifetime death as a dead object; in sw7craft s6-tank-ffa3 retail
    /// kept five of them when a Stinger site was placed over them at 10252.
    #[test]
    fn an_inert_object_is_never_removable_for_construction() {
        with_game(|list, ctx, _| {
            let effect = ctx.things.find_index(b"InertEffect").unwrap();
            let wreck = ctx.things.find_index(b"Wreck").unwrap();
            let effect = new_object(list, ctx, effect, None, 0).unwrap();
            let wreck = new_object(list, ctx, wreck, None, 0).unwrap();
            assert!(!is_removable_for_construction(list, ctx, effect));
            assert!(!is_removable_for_construction(list, ctx, wreck));
            list.objects[effect].effectively_dead = true;
            list.objects[wreck].effectively_dead = true;
            assert!(!is_removable_for_construction(list, ctx, effect));
            assert!(is_removable_for_construction(list, ctx, wreck));
        });
    }

    /// `AIPlayer::findFactory` (ea-AIPlayer.cpp:1419-1423) clears the
    /// object of an entry whose building another player controls and
    /// leaves its timestamp, so the rebuild delay later runs from when it
    /// was built. e3-stealth-garrison-ffa3's player 4 rebuilt a captured
    /// arms dealer at 11814 this way.
    #[test]
    fn finding_a_factory_clears_an_entry_another_player_controls() {
        with_game(|list, ctx, computer| {
            let human = (1..ctx.players.players.len())
                .find(|&p| p != computer)
                .expect("the human player");
            let lost = depot(list, ctx, player_team(ctx, human));
            let kept = depot(list, ctx, player_team(ctx, computer));
            let (lost_id, kept_id) = (list.objects[lost].id, list.objects[kept].id);
            ctx.players.players[computer].build_list = vec![
                build_entry(b"Depot", lost_id),
                build_entry(b"Depot", kept_id),
            ];
            let dozer = ctx.things.find_index(b"Dozer").unwrap();

            assert_eq!(find_factory(list, ctx, computer, dozer, true), None);
            let entries = &ctx.players.players[computer].build_list;
            assert_eq!(
                (entries[0].object_id, entries[0].object_timestamp),
                (INVALID_ID, 7)
            );
            assert_eq!(
                (entries[1].object_id, entries[1].object_timestamp),
                (kept_id, 7)
            );
        });
    }

    #[test]
    fn an_under_construction_building_does_not_satisfy_a_prerequisite() {
        with_game(|list, ctx, computer| {
            let team = player_team(ctx, computer);
            let prereq = ctx.things.find_index(b"Prereq").unwrap();
            let target = ctx.things.find_index(b"NeedsPrereq").unwrap();
            let building =
                new_object(list, ctx, prereq, team, OBJECT_STATUS_UNDER_CONSTRUCTION).unwrap();

            // `ProductionPrerequisite::isSatisfied` counts through
            // `Player::countObjectsByThingTemplate` with
            // `ignoreUnderConstruction = TRUE`.
            assert!(!can_build(list, ctx, computer, target));

            list.objects[building].status &= !OBJECT_STATUS_UNDER_CONSTRUCTION;
            assert!(can_build(list, ctx, computer, target));
        });
    }

    #[test]
    fn an_idle_command_wakes_an_already_idle_ai() {
        with_game(|list, ctx, computer| {
            let team = player_team(ctx, computer);
            let template = ctx.things.find_index(b"IdleRanger").unwrap();
            let ranger = new_object(list, ctx, template, team, 0).unwrap();
            let module = ai_module(list, ranger).unwrap();
            list.objects[ranger].modules[module]
                .update
                .as_mut()
                .unwrap()
                .set_next_call_frame(1000, crate::update::Phase::Normal);

            ai_idle_from(list, ctx, ranger, CommandSource::Ai).unwrap();

            let ModuleState::Ai(state) = &list.objects[ranger].modules[module].state else {
                unreachable!("an AI module");
            };
            // `AIIdleState::onEnter` resets the mood check and draws an
            // offset even when the machine was already idle
            // (`reference/ea-AIUpdate.cpp:3091-3116`); `setState` then
            // wakes the module (`reference/ea-AIStates.cpp:1050-1060`).
            assert_eq!(
                state.next_mood_check_time,
                ctx.frame.wrapping_add(ctx.force_idle_frames)
            );
            assert!(state.randomly_offset_mood_check);
            assert_eq!(
                state.machine.as_ref().unwrap().state,
                crate::module::AiStateId::Idle
            );
            assert!(
                list.objects[ranger].modules[module]
                    .update
                    .as_ref()
                    .unwrap()
                    .next_call_frame()
                    <= ctx.frame.wrapping_add(1)
            );
        });
    }

    #[test]
    fn an_idle_command_clears_a_busy_state() {
        with_game(|list, ctx, computer| {
            let team = player_team(ctx, computer);
            let template = ctx.things.find_index(b"IdleRanger").unwrap();
            let ranger = new_object(list, ctx, template, team, 0).unwrap();
            let module = ai_module(list, ranger).unwrap();
            let ModuleState::Ai(state) = &mut list.objects[ranger].modules[module].state else {
                unreachable!("an AI module");
            };
            state.machine.as_mut().unwrap().state = crate::module::AiStateId::Busy;

            ai_idle_from(list, ctx, ranger, CommandSource::Ai).unwrap();

            let ModuleState::Ai(state) = &list.objects[ranger].modules[module].state else {
                unreachable!("an AI module");
            };
            // `privateIdle` always sets AI_IDLE (`reference/ea-AIUpdate.cpp:3091-3098`);
            // `exit_state_to_clear` alone leaves a current Busy state alone.
            assert_eq!(
                state.machine.as_ref().unwrap().state,
                crate::module::AiStateId::Idle
            );
        });
    }

    #[test]
    fn a_skill_award_of_twenty_at_modifier_one_becomes_twenty_one() {
        with_game(|list, ctx, computer| {
            ctx.players.players[computer].skill_points = 0;
            ctx.players.players[computer].skill_points_modifier = 1.0;
            crate::special_power::add_skill_points(list, ctx, computer, 20).unwrap();
            // `REAL_TO_INT_CEIL(1.0 * 20)` is 21 in the retail helper.
            assert_eq!(ctx.players.players[computer].skill_points, 21);
        });
    }

    #[test]
    fn a_completed_rebuild_replaces_the_hole_in_its_build_list_entry() {
        with_game(|list, ctx, computer| {
            let team = player_team(ctx, computer);
            let building = depot(list, ctx, team);
            let building_id = list.objects[building].id;
            list.objects[building].status |= OBJECT_STATUS_UNDER_CONSTRUCTION;
            let (_, hole_id) = hole(list, ctx, team, building_id);
            ctx.players.players[computer].build_list = vec![build_entry(b"Depot", hole_id)];

            on_structure_produced(list, ctx, computer, building).unwrap();

            let entry = &ctx.players.players[computer].build_list[0];
            assert_eq!(entry.object_id, building_id);
            // The fallback only reconnects the entry: it does not run the
            // direct match's property, status or upgrade work.
            assert!(entry.under_construction);
            assert_eq!(entry.object_timestamp, 7);
            assert_ne!(
                list.objects[building].status & OBJECT_STATUS_UNDER_CONSTRUCTION,
                0
            );
            assert!(list.find(hole_id).is_some());
        });
    }

    #[test]
    fn a_rebuild_of_another_template_keeps_the_hole_in_its_entry() {
        with_game(|list, ctx, computer| {
            let team = player_team(ctx, computer);
            let building = depot(list, ctx, team);
            let building_id = list.objects[building].id;
            let (_, hole_id) = hole(list, ctx, team, building_id);
            ctx.players.players[computer].build_list = vec![build_entry(b"Dozer", hole_id)];

            on_structure_produced(list, ctx, computer, building).unwrap();

            let entry = &ctx.players.players[computer].build_list[0];
            assert_eq!(entry.object_id, hole_id);
            assert!(entry.under_construction);
        });
    }

    #[test]
    fn a_rebuild_naming_another_building_keeps_the_hole_in_its_entry() {
        with_game(|list, ctx, computer| {
            let team = player_team(ctx, computer);
            let building = depot(list, ctx, team);
            let other = depot(list, ctx, team);
            let other_id = list.objects[other].id;
            let (_, hole_id) = hole(list, ctx, team, other_id);
            ctx.players.players[computer].build_list = vec![build_entry(b"Depot", hole_id)];

            on_structure_produced(list, ctx, computer, building).unwrap();

            let entry = &ctx.players.players[computer].build_list[0];
            assert_eq!(entry.object_id, hole_id);
            assert!(entry.under_construction);
        });
    }

    #[test]
    fn a_direct_build_list_match_wins_over_a_rebuild_hole() {
        with_game(|list, ctx, computer| {
            let team = player_team(ctx, computer);
            let building = depot(list, ctx, team);
            let building_id = list.objects[building].id;
            list.objects[building].status |= OBJECT_STATUS_UNDER_CONSTRUCTION;
            let (_, hole_id) = hole(list, ctx, team, building_id);
            ctx.players.players[computer].build_list = vec![
                build_entry(b"Depot", hole_id),
                build_entry(b"Depot", building_id),
            ];

            on_structure_produced(list, ctx, computer, building).unwrap();

            let build_list = &ctx.players.players[computer].build_list;
            // The hole entry is untouched; the direct match does the work.
            assert_eq!(build_list[0].object_id, hole_id);
            assert!(build_list[0].under_construction);
            assert_eq!(build_list[1].object_id, building_id);
            assert!(!build_list[1].under_construction);
            assert_eq!(
                list.objects[building].status & OBJECT_STATUS_UNDER_CONSTRUCTION,
                0
            );
        });
    }
}
