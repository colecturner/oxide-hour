// Based on EA's SpecialPowerModule.cpp and ParticleUplinkCannonUpdate.cpp;
// see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Special powers' timers (`SpecialPowerModule`, which every special
//! power module derives from) and `ParticleUplinkCannonUpdate`, the
//! particle cannon's charge cycle around its power's timer.

use crate::ai_player::potential_collisions;
use crate::art::condition_bit;
use crate::module::ModuleState;
use crate::object::{
    new_object, set_position, NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::{active_extent_hi, real_to_int_ceil, real_to_int_floor};
use crate::pathfind::{maximum_pathfind_extent, CellType, PATHFIND_CELL_SIZE_F};
use crate::player::Player;
use crate::terrain::ground_height;
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_core::name_key::NameKey;
use iron_dunes_data::command::COMMAND_OPTION_NAMES;
use iron_dunes_data::module::{
    CashHackSpecialPowerModuleData, MissileLauncherBuildingUpdateModuleData, ModuleData,
    OclSpecialPowerModuleData, ParticleUplinkCannonUpdateModuleData, SpecialPowerModuleData,
};
use iron_dunes_data::ocl::OclNugget;
use iron_dunes_data::science::ScienceType;
use iron_dunes_data::special_power::{SpecialPowerStore, SpecialPowerTemplate};
use iron_dunes_data::thing::{GeometryInfo, GEOMETRY_NAMES};
use std::f32::consts::TAU;
use std::io;

const OBJECT_STATUS_SOLD: u128 = 1 << 19;

/// `CREATE_ABOVE_LOCATION_HEIGHT`.
const CREATE_ABOVE_LOCATION_HEIGHT: f32 = 300.0;
/// `MAX_ADJUST_RADIUS`.
const MAX_ADJUST_RADIUS: f32 = 500.0;
/// `ringSpacing` in `PartitionManager::findPositionAround`.
const POSITION_RING_SPACING: f32 = 5.0;

fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message.to_owned())
}

thread_local! {
    /// `TheGlobalData->m_specialPowerViewObjectName`. The original reads
    /// this process-wide value directly; the port's logic crate has no
    /// global-data context of its own, so the game data (or a test) publishes
    /// it here.
    static SPECIAL_POWER_VIEW_OBJECT_NAME: std::cell::RefCell<Vec<u8>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Publish `TheGlobalData->m_specialPowerViewObjectName` for
/// [`create_view_object`]. The name is empty until the game data sets it,
/// which makes the view object a no-op, as the original's empty name is.
pub fn set_special_power_view_object_name(name: &[u8]) {
    SPECIAL_POWER_VIEW_OBJECT_NAME.with(|published| *published.borrow_mut() = name.to_vec());
}

fn special_power_view_object_name() -> Vec<u8> {
    SPECIAL_POWER_VIEW_OBJECT_NAME.with(|published| published.borrow().clone())
}

/// `SpecialPowerModule`'s timer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpecialPowerTimer {
    /// The power's template's name.
    pub power: Vec<u8>,
    pub available_on_frame: u32,
    pub paused_count: u32,
    pub paused_on_frame: u32,
    pub paused_percent: f32,
}

fn template<'a>(
    store: &'a SpecialPowerStore,
    data: &SpecialPowerModuleData,
) -> io::Result<&'a SpecialPowerTemplate> {
    data.special_power
        .as_deref()
        .and_then(|name| store.find(name))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "a special power module without its special power",
            )
        })
}

impl SpecialPowerTimer {
    /// The constructor: a power of an object not under construction
    /// starts recharging (`startPowerRecharge`: ready after its reload
    /// time), unless its timer is the player's, shared, which only a
    /// science or its use starts. One that starts paused pauses its
    /// countdown. The public timer is the UI's. The constructor has the
    /// object's controlling player, as the original `pauseCountdown` does.
    pub(crate) fn new(
        store: &SpecialPowerStore,
        data: &SpecialPowerModuleData,
        status: u128,
        now: u32,
        player: &mut Player,
    ) -> io::Result<Self> {
        let power = template(store, data)?;
        let mut timer = Self {
            power: power.name.clone(),
            ..Self::default()
        };
        if status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0 && !power.shared_synced_timer {
            timer.available_on_frame = now.wrapping_add(power.reload_time);
        }
        if data.starts_paused {
            // `pauseCountdown(TRUE)` asks `getPercentReady`, which starts a
            // shared power's player frame now.
            timer.pause_countdown(power, Some(player), now)?;
        }
        Ok(timer)
    }

    /// `isReady`: past the player's shared ready frame, or unpaused and
    /// past its available frame.
    fn is_ready(
        &self,
        power: &SpecialPowerTemplate,
        player: Option<&mut Player>,
        now: u32,
    ) -> io::Result<bool> {
        if power.shared_synced_timer {
            if let Some(player) = player {
                return Ok(now >= player.get_or_start_special_power_ready_frame(&power.name, now));
            }
        }
        Ok(self.paused_count == 0 && now >= self.available_on_frame)
    }

    /// `getPercentReady`.
    fn percent_ready(
        &self,
        power: &SpecialPowerTemplate,
        mut player: Option<&mut Player>,
        now: u32,
    ) -> io::Result<f32> {
        if self.paused_count > 0 && self.paused_percent == 1.0 {
            return Ok(0.99999);
        }
        if self.is_ready(power, player.as_deref_mut(), now)? {
            return Ok(1.0);
        }
        if self.paused_count > 0 {
            return Ok(self.paused_percent);
        }
        let ready = match player {
            Some(player) if power.shared_synced_timer => {
                player.get_or_start_special_power_ready_frame(&power.name, now)
            }
            _ => self.available_on_frame,
        };
        let left = ready.wrapping_sub(now);
        Ok(1.0 - (left as f32 / power.reload_time as f32))
    }

    /// `pauseCountdown(TRUE)`: the first pause records its frame and
    /// percent.
    fn pause_countdown(
        &mut self,
        power: &SpecialPowerTemplate,
        player: Option<&mut Player>,
        now: u32,
    ) -> io::Result<()> {
        if self.paused_count == 0 {
            self.paused_on_frame = now;
            self.paused_percent = self.percent_ready(power, player, now)?;
        }
        self.paused_count += 1;
        Ok(())
    }

    /// `pauseCountdown(FALSE)`: an unpause of a paused timer; only the
    /// last one shifts the ready frame by the time it spent paused.
    fn unpause_countdown(&mut self, now: u32) {
        if self.paused_count > 0 {
            self.paused_count -= 1;
            if self.paused_count == 0 {
                self.available_on_frame = self
                    .available_on_frame
                    .wrapping_add(now.wrapping_sub(self.paused_on_frame));
            }
        }
    }

    /// `getReadyFrame`: the player's shared frame; or a paused or
    /// disabled power's is later by the frames since it paused.
    fn ready_frame(
        &self,
        power: &SpecialPowerTemplate,
        player: Option<&mut Player>,
        disabled: bool,
        now: u32,
    ) -> u32 {
        if power.shared_synced_timer {
            if let Some(player) = player {
                return player.get_or_start_special_power_ready_frame(&power.name, now);
            }
        }
        if self.paused_count > 0 || disabled {
            let paused = now.wrapping_sub(self.paused_on_frame);
            self.available_on_frame.wrapping_add(paused)
        } else {
            self.available_on_frame
        }
    }
}

/// `SpecialPowerModule::onSpecialPowerCreation` and `setReadyFrame`, as
/// `Player::addScience` wakes a power that needs the science: it is ready
/// now.
fn wake_for_science(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialPowerModuleData,
) -> io::Result<()> {
    on_special_power_creation(list, ctx, object, module, data)?;
    let now = ctx.frame;
    let ModuleState::SpecialPower(timer) = &mut list.objects[object].modules[module].state else {
        unreachable!("a special power module");
    };
    timer.available_on_frame = now;
    timer.paused_on_frame = now;
    Ok(())
}

/// `CashBountyPower`'s raise of its player's bounty.
fn raise_cash_bounty(player: &mut crate::player::Player, bounty: f32) {
    if bounty > player.cash_bounty_percent {
        player.cash_bounty_percent = bounty;
    }
}

/// `CashBountyPower::onObjectCreated`: its player's bounty rises, if the
/// player has the power's science.
pub(crate) fn cash_bounty_on_object_created(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    d: &iron_dunes_data::module::CashBountyPowerModuleData,
) -> io::Result<()> {
    let store = ctx.special_powers;
    let science = template(store, &d.power)?.required_science;
    let player = controlling_player(list, ctx, object);
    let player = &mut ctx.players.players[player];
    if player.has_science(science) {
        raise_cash_bounty(player, d.default_bounty);
    }
    Ok(())
}

/// `SpecialPowerModule::onSpecialPowerCreation`, and `CashBountyPower`'s:
/// the recharge starts, a shared power being ready to fire, unless it
/// starts paused. The public timer is the UI's.
pub(crate) fn on_special_power_creation(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialPowerModuleData,
) -> io::Result<()> {
    if let Some(ModuleData::CashBountyPower(d)) = module_data(list, ctx, object, module) {
        let player = controlling_player(list, ctx, object);
        raise_cash_bounty(&mut ctx.players.players[player], d.default_bounty);
    }
    let store = ctx.special_powers;
    let power = template(store, data)?;
    let now = ctx.frame;
    let controlling = controlling_player(list, ctx, object);
    let player = &mut ctx.players.players[controlling];
    let ModuleState::SpecialPower(timer) = &mut list.objects[object].modules[module].state else {
        unreachable!("a special power module");
    };
    if power.shared_synced_timer {
        player.reset_or_start_special_power_ready_frame(&power.name, power.reload_time, now);
        player.express_special_power_ready_frame(&power.name, now);
        timer.available_on_frame = player.get_or_start_special_power_ready_frame(&power.name, now);
    } else {
        timer.available_on_frame = now.wrapping_add(power.reload_time);
    }
    if data.starts_paused {
        timer.pause_countdown(power, Some(player), now)?;
    }
    Ok(())
}

/// `Player::addSkillPoints`, its modifier never set from 1: capped at the
/// lowest points of the rank at the cap, each rank's level up being reached.
pub(crate) fn add_skill_points(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    delta: i32,
) -> io::Result<()> {
    let delta = (ctx.players.players[player].skill_points_modifier * delta as f32).ceil() as i32;
    if delta == 0 {
        return Ok(());
    }
    let ranks = ctx.ranks;
    let cap = list.rank_level_limit.min(ranks.ranks.len() as i32);
    let point_cap = usize::try_from(cap - 1)
        .ok()
        .and_then(|i| ranks.ranks.get(i))
        .map_or(i32::MAX, |r| r.skill_points_needed);
    let p = &mut ctx.players.players[player];
    p.skill_points = point_cap.min(p.skill_points.saturating_add(delta));
    while ctx.players.players[player].skill_points >= ctx.players.players[player].level_up {
        let next = ctx.players.players[player].rank_level + 1;
        let next = next.min(cap);
        set_rank_level(list, ctx, player, next)?;
    }
    Ok(())
}

/// `Player::setRankLevel`, upward: each rank's purchase points and
/// sciences, and the next rank's points to reach. The notices are the
/// client's. Going down a rank loses everything.
pub(crate) fn set_rank_level(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    level: i32,
) -> io::Result<()> {
    let ranks = ctx.ranks;
    let rank = |level: i32| {
        usize::try_from(level - 1)
            .ok()
            .and_then(|i| ranks.ranks.get(i))
    };
    let level = level
        .min(ranks.ranks.len() as i32)
        .max(1)
        .min(list.rank_level_limit);
    if level == ctx.players.players[player].rank_level {
        return Ok(());
    }
    if level < ctx.players.players[player].rank_level {
        // resetRank, whose resetSciences tells the modules of rank 1's.
        let template = ctx.players.players[player]
            .template
            .and_then(|t| ctx.player_templates.templates.get(t));
        let intrinsic = template.map_or(Vec::new(), |t| t.intrinsic_sciences.clone());
        ctx.players.players[player].reset_rank(template, ranks);
        for &science in rank(1).map_or(&[][..], |r| &r.sciences_granted) {
            if !intrinsic.contains(&science) {
                ctx.players.players[player]
                    .sciences
                    .retain(|&s| s != science);
                add_science(list, ctx, player, science)?;
            }
        }
    }
    for i in ctx.players.players[player].rank_level + 1..=level {
        let Some(rank) = rank(i) else {
            continue;
        };
        let p = &mut ctx.players.players[player];
        p.science_purchase_points =
            (p.science_purchase_points + rank.science_purchase_points_granted).max(0);
        p.skill_points = p.skill_points.max(rank.skill_points_needed);
        for &science in &rank.sciences_granted {
            add_science(list, ctx, player, science)?;
        }
        ctx.players.players[player].level_down = rank.skill_points_needed;
    }
    let p = &mut ctx.players.players[player];
    p.level_up = rank(level + 1).map_or(i32::MAX, |r| r.skill_points_needed);
    p.rank_level = level;
    Ok(())
}

/// `SpecialPowerModule::pauseCountdown`, by a script, on the object's first
/// module for the power.
pub(crate) fn pause_countdown_for_script(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    pause: bool,
) -> io::Result<()> {
    let now = ctx.frame;
    let Some(template) = ctx.special_powers.find(power) else {
        return Ok(());
    };
    let player = crate::upgrade::controlling_player(list, ctx, object);
    let timer = list.objects[object]
        .modules
        .iter_mut()
        .find_map(|m| match &mut m.state {
            ModuleState::SpecialPower(timer) if timer.power == power => Some(timer),
            _ => None,
        });
    if let Some(timer) = timer {
        if pause {
            timer.pause_countdown(template, Some(&mut ctx.players.players[player]), now)?;
        } else {
            timer.unpause_countdown(now);
        }
    }
    Ok(())
}

/// `Object::pauseAllSpecialPowers`: every special-power module of the
/// object, in module order, pauses or unpauses its countdown. A pause
/// that has no template is impossible for a constructed timer; like the
/// original's null module, it leaves the timer alone.
pub(crate) fn pause_all_special_powers(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    disabling: bool,
) {
    let now = ctx.frame;
    let controlling = crate::upgrade::controlling_player(list, ctx, object);
    for module in 0..list.objects[object].modules.len() {
        let power = if disabling {
            crate::upgrade::module_data(list, ctx, object, module)
                .and_then(|data| data.special_power_module())
                .and_then(|data| data.special_power.as_deref())
                .and_then(|name| ctx.special_powers.find(name))
        } else {
            None
        };
        let ModuleState::SpecialPower(timer) = &mut list.objects[object].modules[module].state
        else {
            continue;
        };
        if disabling {
            if let Some(power) = power {
                // `getPercentReady` only fails on impossible module data.
                let _ =
                    timer.pause_countdown(power, Some(&mut ctx.players.players[controlling]), now);
            }
        } else {
            timer.unpause_countdown(now);
        }
    }
}

/// `TheOCLCreateLocTypeNames`' `OCLCreateLocType` values.
const CREATE_AT_EDGE_NEAR_SOURCE: usize = 0;
const CREATE_AT_EDGE_NEAR_TARGET: usize = 1;
const CREATE_AT_LOCATION: usize = 2;
const USE_OWNER_OBJECT: usize = 3;
const CREATE_ABOVE_LOCATION: usize = 4;
const CREATE_AT_EDGE_FARTHEST_FROM_TARGET: usize = 5;

/// `OCLSpecialPower::findOCL`: the first `UpgradeOCL` whose science the
/// controlling player has, otherwise the default list.
fn find_ocl(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    data: &OclSpecialPowerModuleData,
) -> Option<NameKey> {
    let player = controlling_player(list, ctx, object);
    for upgrade in &data.upgrade_ocl {
        if ctx.players.players[player].has_science(upgrade.science) {
            return upgrade.ocl;
        }
    }
    data.default_ocl
}

/// `TerrainLogic::findFarthestEdgePoint`: the extent corner diagonally
/// farthest from the point, at the ground's height.
fn find_farthest_edge_point(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    farthest_from: [f32; 3],
) -> [f32; 3] {
    let hi = active_extent_hi(list.partition.active_boundary, ctx.terrain);
    let mut point = farthest_from;
    point[0] = if farthest_from[0] < hi[0] / 2.0 {
        hi[0]
    } else {
        0.0
    };
    point[1] = if farthest_from[1] < hi[1] / 2.0 {
        hi[1]
    } else {
        0.0
    };
    point[2] = ground_height(ctx.terrain, point[0], point[1]);
    point
}

fn geometry_type(name: &str) -> usize {
    GEOMETRY_NAMES
        .iter()
        .position(|n| *n == name)
        .expect("a geometry type")
}

/// `PartitionManager::tryPosition` with `FPF_CLEAR_CELLS_ONLY`: the ground
/// there, not a cliff, a clear pathfind cell, not underwater, and clear of
/// every object's 5-unit sphere.
fn try_passable_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    center: [f32; 3],
    dist: f32,
    angle: f32,
) -> io::Result<Option<[f32; 3]>> {
    let (x, y) = (
        dist * angle.cos() + center[0],
        dist * angle.sin() + center[1],
    );
    let pos = [x, y, ground_height(ctx.terrain, x, y)];
    if (pos[2] - center[2]).abs() > 1e10 {
        return Ok(None);
    }
    if ctx.terrain.is_some_and(|t| t.is_cliff_cell(x, y)) {
        return Ok(None);
    }
    let cell = |v: f32| real_to_int_floor(v / PATHFIND_CELL_SIZE_F);
    match list.pathfinder.cell(cell(x), cell(y)) {
        Some(c) if c.kind == CellType::Clear => {}
        _ => return Ok(None),
    }
    if let Some(terrain) = ctx.terrain {
        if terrain.is_underwater(x, y)? {
            return Ok(None);
        }
    }
    let geometry = GeometryInfo {
        geometry_type: geometry_type("SPHERE"),
        is_small: true,
        height: 5.0,
        major_radius: 5.0,
        minor_radius: 5.0,
    };
    if !potential_collisions(list, geometry, pos, angle, true)?.is_empty() {
        return Ok(None);
    }
    Ok(Some(pos))
}

/// `PartitionManager::findPositionAround` with `FPF_CLEAR_CELLS_ONLY`, a
/// random start angle and rings outward from the center. Off the map the
/// center itself. None when no clear spot is within `MAX_ADJUST_RADIUS`.
fn find_passable_position_around(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    center: [f32; 3],
) -> io::Result<Option<[f32; 3]>> {
    let hi = maximum_pathfind_extent(ctx);
    if !(0.0 < center[0] && center[0] < hi[0] && 0.0 < center[1] && center[1] < hi[1]) {
        return Ok(Some(center));
    }
    let start_angle = ctx.random.real_f32(0.0, TAU);
    let mut dist = 0.0;
    while dist <= MAX_ADJUST_RADIUS {
        let angle_spacing = if dist == 0.0 {
            TAU
        } else {
            (POSITION_RING_SPACING / (dist + 1.0)) * (TAU / 6.0)
        };
        let samples = real_to_int_ceil((TAU / angle_spacing) / 2.0);
        for i in 0..samples {
            let turn = angle_spacing * i as f32;
            if let Some(found) = try_passable_position(list, ctx, center, dist, start_angle + turn)?
            {
                return Ok(Some(found));
            }
            if i != 0 {
                if let Some(found) =
                    try_passable_position(list, ctx, center, dist, start_angle - turn)?
                {
                    return Ok(Some(found));
                }
            }
        }
        dist += POSITION_RING_SPACING;
    }
    Ok(None)
}

/// Whether the list has a `DeliverPayload` nugget. Only the location-less
/// `OCLSpecialPower::doSpecialPower` passes `createOwner == false` (the
/// five-argument `Bool` overload), and then the delivery's transport is
/// the source object itself, which the ported creation path cannot
/// express.
fn has_deliver_payload(ctx: &NewObjectContext<'_>, ocl: Option<NameKey>) -> bool {
    ocl.and_then(|key| ctx.ocls.lists.get(&key))
        .is_some_and(|ocl| {
            ocl.nuggets
                .iter()
                .any(|n| matches!(n, OclNugget::DeliverPayload(_)))
        })
}

/// `OCLSpecialPower::doSpecialPowerAtLocation`: the disabled check, the
/// optional passable adjustment, the base `SpecialPowerModule` action (its
/// paused gate still lets the OCL run afterwards) and the creation at the
/// module's `CreateLocation`. `OCLSpecialPower::doSpecialPower` has no
/// target: it skips the adjustment and `CreateLocation`, and creates at
/// the source with `createOwner` false (`locationless`). The creation's
/// angle is the caller's; the ported callers all pass `INVALID_ANGLE`.
#[allow(clippy::too_many_arguments)]
fn ocl_do_special_power_at_location(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    power: &[u8],
    data: &OclSpecialPowerModuleData,
    loc: [f32; 3],
    angle: Option<f32>,
    locationless: bool,
) -> io::Result<()> {
    if list.objects[object].disabled_mask != 0 {
        return Ok(());
    }
    let mut target = loc;
    if !locationless && data.is_ocl_adjust_position_to_passable {
        if let Some(adjusted) = find_passable_position_around(list, ctx, target)? {
            target = adjusted;
        }
    }
    // `SpecialPowerModule::doSpecialPowerAtLocation`: a paused power tells
    // no update module and does not trigger or recharge. `OCLSpecialPower`
    // still runs its list afterwards.
    let paused = match &list.objects[object].modules[module].state {
        ModuleState::SpecialPower(timer) => timer.paused_count > 0,
        _ => false,
    };
    if !paused {
        if let Some((at, ability)) =
            crate::special_ability::module_for_power(list, ctx, object, power)
        {
            crate::special_ability::initiate_intent(
                list,
                ctx,
                object,
                at,
                ability,
                None,
                Some(target),
            )?;
        }
        if !data.power.update_module_starts_attack {
            // `OCLSpecialPower::doSpecialPower` also calls the base's
            // location form, with the source's position; the location-less
            // form above passes that as `loc`/`target`.
            mark_triggered_at(list, ctx, object, power, Some(target))?;
        }
    }
    let ocl = find_ocl(list, ctx, object, data);
    let source = list.objects[object].position;
    let mut creation = target;
    // `doSpecialPowerAtLocation` and its object form create the owner;
    // only the location-less `doSpecialPower` passes `createOwner` false.
    let create_owner = !locationless;
    if !locationless {
        match data.create_loc {
            CREATE_AT_EDGE_NEAR_SOURCE => {
                creation = crate::ocl::find_closest_edge_point(list, ctx, source)
            }
            CREATE_AT_EDGE_NEAR_TARGET => {
                creation = crate::ocl::find_closest_edge_point(list, ctx, target)
            }
            CREATE_AT_LOCATION => {}
            // The six-argument call in retail resolves to the `Real angle`
            // overload, so its `false` is `lifetimeFrames`, not
            // `createOwner`: a delivery still creates its transport.
            USE_OWNER_OBJECT => {}
            CREATE_ABOVE_LOCATION => creation[2] += CREATE_ABOVE_LOCATION_HEIGHT,
            CREATE_AT_EDGE_FARTHEST_FROM_TARGET => {
                creation = find_farthest_edge_point(list, ctx, target);
                creation[2] += CREATE_ABOVE_LOCATION_HEIGHT;
            }
            _ => return Ok(()),
        }
    }
    if !create_owner && has_deliver_payload(ctx, ocl) {
        return Err(unsupported(
            "an object creation list's delivery at its owner object is not ported",
        ));
    }
    crate::ocl::create_at(list, ctx, ocl, object, creation, Some(target), angle)?;
    Ok(())
}

/// `Object::getSpecialPowerModule` of the power, `doSpecialPowerAtLocation`
/// of what it finds. `CleanupAreaPower`, `CashHackSpecialPower` and
/// `DefectorSpecialPower` (which only allow objects) and `OCLSpecialPower`,
/// including its view object, are ported; the other subclasses remain stops.
pub fn do_special_power_at_location(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    pos: [f32; 3],
) -> io::Result<()> {
    if ctx.special_powers.find(power).is_none() {
        return Ok(());
    }
    let found = (0..list.objects[object].modules.len()).find_map(|m| {
        let data = module_data(list, ctx, object, m)?;
        data.special_power_module()
            .is_some_and(|p| p.special_power.as_deref() == Some(power))
            .then_some((m, data))
    });
    match found {
        None => Ok(()),
        Some((_, ModuleData::CleanupAreaPower(d))) => {
            if list.objects[object].disabled_mask != 0 {
                return Ok(());
            }
            crate::heal::set_cleanup_area_parameters(list, ctx, object, pos, d.cleanup_move_range)
        }
        Some((module, ModuleData::OclSpecialPower(d))) => {
            ocl_do_special_power_at_location(list, ctx, object, module, power, d, pos, None, false)
        }
        Some((_, ModuleData::CashHackSpecialPower(_))) => Ok(()),
        Some((_, ModuleData::DefectorSpecialPower(_))) => Ok(()),
        Some(_) => Err(unsupported(
            "doing this special power at a location is not ported",
        )),
    }
}

/// `Object::doSpecialPowerAtObject`, with `SpecialPowerModule`'s: nothing
/// while disabled; while paused its ability is not told and its power is not
/// triggered, though an extending module's own action still runs. Its ability
/// is told, and a power that does not wait for its ability is triggered at
/// the target. `SpecialAbility`, `CashHackSpecialPower`,
/// `DefectorSpecialPower` and `OCLSpecialPower` are ported, and a battle plan
/// reads the button's options.
pub fn do_special_power_at_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    target: usize,
) -> io::Result<()> {
    do_special_power_at_object_with_options(list, ctx, object, power, target, 0)
}

/// `Object::doSpecialPowerAtObject` with the command button's options.
pub fn do_special_power_at_object_with_options(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    target: usize,
    options: u32,
) -> io::Result<()> {
    do_special_power_on(list, ctx, object, power, Some(target), options)
}

/// `Object::doSpecialPower`, forced by a script, with the module's
/// `doSpecialPower`: as `do_special_power_at_object` with no target. A
/// `BaikonurLaunchPower` (doing nothing while disabled) then opens its
/// door, paused or not: the rocket lifts off.
pub fn do_special_power(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
) -> io::Result<()> {
    do_special_power_with_options(list, ctx, object, power, 0)
}

/// `Object::doSpecialPower` with the command button's options: a battle
/// plan's command picks it by `OPTION_ONE`, `OPTION_TWO` or
/// `OPTION_THREE`.
pub fn do_special_power_with_options(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    options: u32,
) -> io::Result<()> {
    do_special_power_on(list, ctx, object, power, None, options)
}

/// The battle plan a command's options ask for: `initiateIntentToDoSpecialPower`
/// checks `OPTION_ONE`, then `OPTION_TWO`, then `OPTION_THREE`, and no
/// option selects nothing.
fn battle_plan_for_options(options: u32) -> Option<crate::battle_plan::Plan> {
    let set = |name: &str| {
        let bit = COMMAND_OPTION_NAMES
            .iter()
            .position(|&o| o == name)
            .expect("a command option");
        options & (1 << bit) != 0
    };
    if set("OPTION_ONE") {
        Some(crate::battle_plan::Plan::Bombardment)
    } else if set("OPTION_TWO") {
        Some(crate::battle_plan::Plan::HoldTheLine)
    } else if set("OPTION_THREE") {
        Some(crate::battle_plan::Plan::SearchAndDestroy)
    } else {
        None
    }
}

/// `CashHackSpecialPower::findAmountToSteal`: the first `UpgradeMoneyAmount`
/// whose science the source's controlling player has, otherwise the default
/// amount.
fn cash_hack_amount_to_steal(
    ctx: &NewObjectContext<'_>,
    player: usize,
    data: &CashHackSpecialPowerModuleData,
) -> i32 {
    let controller = &ctx.players.players[player];
    for upgrade in &data.upgrades {
        if controller.has_science(upgrade.science) {
            return upgrade.amount_to_steal;
        }
    }
    data.default_amount_to_steal
}

/// `CashHackSpecialPower::doSpecialPowerAtObject`'s extension of the base:
/// `min(desired, target money)` is withdrawn from the target's player,
/// deposited with the source's and counted as the source player's earned
/// money. The client's floating text and the money sounds are not ported.
fn cash_hack_steal(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    target: usize,
    data: &CashHackSpecialPowerModuleData,
) {
    let source_player = controlling_player(list, ctx, object);
    let target_player = controlling_player(list, ctx, target);
    let desired = cash_hack_amount_to_steal(ctx, source_player, data);
    // The original `min(desiredAmount, cash)` converts the signed amount to
    // the unsigned money type before comparing.
    let cash = ctx.players.players[target_player].money.min(desired as u32);
    if cash > 0 {
        ctx.players.players[target_player].money -= cash;
        let player = &mut ctx.players.players[source_player];
        player.money = player.money.wrapping_add(cash);
        player.money_earned = player.money_earned.wrapping_add(cash as i32);
    }
}

fn do_special_power_on(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    target: Option<usize>,
    options: u32,
) -> io::Result<()> {
    if list.objects[object].disabled_mask != 0 || ctx.special_powers.find(power).is_none() {
        return Ok(());
    }
    // A BattlePlanUpdate is a special power update module too: its command
    // picks the desired plan before the generic power timer is looked up.
    let battle_plan = (0..list.objects[object].modules.len()).find_map(|m| {
        let data = module_data(list, ctx, object, m)?;
        (matches!(data, ModuleData::BattlePlanUpdate(d) if d.special_power.as_deref() == Some(power)))
            .then_some(m)
    });
    if let Some(module) = battle_plan {
        let timer = list.objects[object].modules.iter().position(
            |m| matches!(&m.state, ModuleState::SpecialPower(timer) if timer.power == power),
        );
        // `SpecialPowerModule::doSpecialPower` returns while its timer is
        // paused, before it tells the update modules.
        if timer.is_some_and(|t| {
            matches!(&list.objects[object].modules[t].state, ModuleState::SpecialPower(s) if s.paused_count > 0)
        }) {
            return Ok(());
        }
        // EA DEBUG_CRASHes and selects nothing for a button without an
        // option; the release build leaves the plan as it is. The base
        // power still triggers (unless its update module starts the
        // attack), as it does after any failed intent.
        if let Some(desired) = battle_plan_for_options(options) {
            let ModuleState::BattlePlan(plan) = &mut list.objects[object].modules[module].state
            else {
                unreachable!("a BattlePlanUpdate");
            };
            plan.desired_plan = Some(desired);
        }
        // The real timer is the first module with this power; the battle
        // plan module is not one. `SpecialPowerModule::doSpecialPower`
        // triggers and recharges it only when its update module does not
        // start the attack itself.
        if let Some(timer) = timer {
            let starts_attack = module_data(list, ctx, object, timer)
                .and_then(ModuleData::special_power_module)
                .is_some_and(|m| m.update_module_starts_attack);
            if !starts_attack {
                mark_triggered(list, ctx, object, power)?;
            }
        }
        return Ok(());
    }
    let found = (0..list.objects[object].modules.len()).find_map(|m| {
        let data = module_data(list, ctx, object, m)?;
        let module = data.special_power_module()?;
        (module.special_power.as_deref() == Some(power)).then_some((m, data, module))
    });
    let Some((timer, data, module)) = found else {
        return Ok(());
    };
    let launch = match data {
        ModuleData::SpecialPower(_)
        | ModuleData::CashHackSpecialPower(_)
        | ModuleData::DefectorSpecialPower(_) => false,
        ModuleData::OclSpecialPower(d) => {
            let pos = target.map_or(list.objects[object].position, |t| list.objects[t].position);
            return ocl_do_special_power_at_location(
                list,
                ctx,
                object,
                timer,
                power,
                d,
                pos,
                None,
                target.is_none(),
            );
        }
        ModuleData::BaikonurLaunchPower(_) if target.is_none() => true,
        _ => {
            let at = if target.is_some() {
                " at an object"
            } else {
                ""
            };
            return Err(unsupported(&format!(
                "doing this special power{at} is not ported"
            )));
        }
    };
    let ModuleState::SpecialPower(state) = &list.objects[object].modules[timer].state else {
        unreachable!("a special power module");
    };
    if state.paused_count == 0 {
        if let Some((at, ability)) =
            crate::special_ability::module_for_power(list, ctx, object, power)
        {
            crate::special_ability::initiate_intent(list, ctx, object, at, ability, target, None)?;
        }
        if !module.update_module_starts_attack {
            // `SpecialPowerModule::doSpecialPowerAtObject` triggers at the
            // object's position; the location-less `doSpecialPower` passes
            // none.
            let location = target.map(|target| list.objects[target].position);
            mark_triggered_at(list, ctx, object, power, location)?;
        }
    }
    if let (ModuleData::DefectorSpecialPower(_), Some(target)) = (data, target) {
        // `DefectorSpecialPower::doSpecialPowerAtObject` calls the base and
        // then defects even when the base returned early for a paused power;
        // only the trigger and recharge are skipped then.
        let detection_time = ctx
            .special_powers
            .find(power)
            .expect("the special power")
            .detection_time;
        let player = controlling_player(list, ctx, object);
        let team = ctx.players.players[player].default_team.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "a defector's player has no default team",
            )
        })?;
        crate::capture::defect_with_detection(list, ctx, target, team, detection_time)?;
    }
    if launch {
        list.objects[object].module_conditions |= condition_bit("DOOR_1_OPENING");
    }
    if let (ModuleData::CashHackSpecialPower(d), Some(target)) = (data, target) {
        cash_hack_steal(list, ctx, object, target, d);
    }
    Ok(())
}

/// `SpecialPowerModule::triggerSpecialPower` with no location: scripts hear
/// of it, the rest of `aboutToDoSpecialPower` is the client's, and the power
/// recharges. A creatable view object, with no location, could not be placed.
pub(crate) fn mark_triggered(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
) -> io::Result<()> {
    mark_triggered_at(list, ctx, object, power, None)
}

/// `SpecialPowerModule::triggerSpecialPower`: `aboutToDoSpecialPower`'s
/// script notice, then `createViewObject` when the trigger has a location,
/// then `startPowerRecharge`, in that order.
fn mark_triggered_at(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    location: Option<[f32; 3]>,
) -> io::Result<()> {
    let Some(template) = ctx.special_powers.find(power).cloned() else {
        return Ok(());
    };
    // `createViewObject` returns at the range, duration, empty-name and
    // missing-template guards before it ever reads `location`. Only a view
    // object it would actually make hits the original's NULL location; the
    // port keeps that sub-case an explicit stop.
    if location.is_none() && view_object_template(ctx, &template).is_some() {
        return Err(unsupported("a special power's view object is not ported"));
    }
    let player = controlling_player(list, ctx, object);
    let id = list.objects[object].id;
    if let Some(scripts) = &mut list.scripts {
        scripts
            .triggered_special_powers
            .push((player, power.to_vec(), id));
    }
    if let Some(location) = location {
        create_view_object(list, ctx, object, &template, location)?;
    }
    let now = ctx.frame;
    let timer = list.objects[object]
        .modules
        .iter_mut()
        .find_map(|m| match &mut m.state {
            ModuleState::SpecialPower(timer) if timer.power == power => Some(timer),
            _ => None,
        });
    let Some(timer) = timer else {
        return Ok(());
    };
    if template.shared_synced_timer {
        ctx.players.players[player].reset_or_start_special_power_ready_frame(
            &template.name,
            template.reload_time,
            now,
        );
    } else {
        timer.available_on_frame = now.wrapping_add(template.reload_time);
    }
    Ok(())
}

/// The template `createViewObject` would make, if any: its guards up to the
/// empty name and the missing template, in the original's order. They run
/// before it reads the location, so a locationless trigger with no
/// creatable view object still notifies scripts and recharges.
fn view_object_template(
    ctx: &NewObjectContext<'_>,
    template: &SpecialPowerTemplate,
) -> Option<usize> {
    if template.view_object_range == 0.0 || template.view_object_duration == 0 {
        return None;
    }
    let name = special_power_view_object_name();
    if name.is_empty() {
        return None;
    }
    ctx.things.find_index(&name)
}

/// `SpecialPowerModule::createViewObject`: the global view object at the
/// trigger's location, on the controlling player's default team. Its
/// `shroud_clearing_range` is the power's `ViewObjectRange`, overriding the
/// template's, and its `DeletionUpdate` lifetime becomes
/// `ViewObjectDuration` frames from now. An empty name or a missing template
/// makes no object, as in the original.
fn create_view_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    template: &SpecialPowerTemplate,
    location: [f32; 3],
) -> io::Result<()> {
    let vision_range = template.view_object_range;
    let vision_duration = template.view_object_duration;
    let Some(view_template) = view_object_template(ctx, template) else {
        return Ok(());
    };
    let player = controlling_player(list, ctx, object);
    let team = ctx.players.players[player].default_team;
    let view = new_object(list, ctx, view_template, team, 0)?;
    set_position(list, ctx, view, location)?;
    // `Object::setShroudClearingRange`: a changed range relooks, unless the
    // object is still at the origin.
    if list.objects[view].shroud_clearing_range != vision_range {
        list.objects[view].shroud_clearing_range = vision_range;
        if list.objects[view].position != [0.0; 3] {
            crate::partition::handle_partition_cell_maintenance(list, ctx, view);
        }
    }
    // `findUpdateModule(NAMEKEY("DeletionUpdate"))` and its
    // `setLifetimeRange`: the delay still draws the logic random value even
    // though both bounds are equal, then wakes the update.
    let Some(module) = list.objects[view]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Deletion { .. }))
    else {
        return Ok(());
    };
    let delay = (ctx
        .random
        .inclusive_i32(vision_duration as i32, vision_duration as i32) as u32)
        .max(1);
    let now = ctx.frame;
    list.objects[view].modules[module].state = ModuleState::Deletion {
        die_frame: now.wrapping_add(delay),
    };
    let o = &list.objects[view];
    let phase = o.modules[module].update_phase(&ctx.things.templates[o.template].behavior_modules);
    list.sleepy_updates.set_wake_frame(
        &mut list.objects,
        crate::update::UpdateRef {
            object: view,
            module,
        },
        now,
        delay,
        phase,
    );
    Ok(())
}

/// `getSpecialPowerModule` with `canUseSpecialPower`, `isReady` and
/// `getReadyFrame`: nothing if the object cannot use the power, then `None`
/// if it is ready, or the frame it will be.
pub(crate) fn ready_for_script(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &SpecialPowerTemplate,
    player: usize,
) -> io::Result<Option<Option<u32>>> {
    let now = ctx.frame;
    let o = &list.objects[object];
    let timer = o.modules.iter().find_map(|m| match &m.state {
        ModuleState::SpecialPower(timer) if timer.power == power.name => Some(timer),
        _ => None,
    });
    let Some(timer) = timer else {
        return Ok(None);
    };
    let p = &mut ctx.players.players[player];
    if power.required_science != iron_dunes_data::science::SCIENCE_INVALID
        && !p.has_science(power.required_science)
    {
        return Ok(None);
    }
    if timer.is_ready(power, Some(&mut *p), now)? {
        return Ok(Some(None));
    }
    Ok(Some(Some(timer.ready_frame(
        power,
        Some(p),
        o.disabled_mask != 0,
        now,
    ))))
}

/// `SpecialPowerModule::setReadyFrame`, by a script: to so many frames from
/// now, or (adding) from when the power is now ready.
pub(crate) fn change_ready_frame_for_script(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    frames: i32,
    add: bool,
) {
    let now = ctx.frame;
    let Some(template) = ctx.special_powers.find(power) else {
        return;
    };
    let player = crate::upgrade::controlling_player(list, ctx, object);
    let disabled = list.objects[object].disabled_mask != 0;
    let timer = list.objects[object]
        .modules
        .iter_mut()
        .find_map(|m| match &mut m.state {
            ModuleState::SpecialPower(timer) if timer.power == power => Some(timer),
            _ => None,
        });
    if let Some(timer) = timer {
        let from = if add {
            timer.ready_frame(
                template,
                Some(&mut ctx.players.players[player]),
                disabled,
                now,
            )
        } else {
            now
        };
        timer.available_on_frame = from.wrapping_add_signed(frames);
        timer.paused_on_frame = now;
    }
}

/// `Player::addScience`: the science is the player's, and wakes every
/// power of its teams' members that needs it. The script engine's notice
/// is not ported, as scripts are not.
pub(crate) fn add_science(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    science: ScienceType,
) -> io::Result<()> {
    if ctx.players.players[player].has_science(science) {
        return Ok(());
    }
    ctx.players.players[player].sciences.push(science);
    // notifyOfAcquiredScience.
    if let Some(scripts) = list.scripts.as_mut() {
        scripts.acquired_sciences.push((player, science));
    }
    let store = ctx.special_powers;
    let teams = ctx.players.players[player].team_prototypes.clone();
    let members: Vec<usize> = ctx
        .teams
        .teams
        .iter()
        .filter(|team| teams.contains(&team.prototype))
        .flat_map(|team| team.members.iter().copied())
        .collect();
    for object in members {
        for module in 0..list.objects[object].modules.len() {
            if !matches!(
                list.objects[object].modules[module].state,
                ModuleState::SpecialPower(_)
            ) {
                continue;
            }
            let Some(data) =
                module_data(list, ctx, object, module).and_then(|d| d.special_power_module())
            else {
                continue;
            };
            if template(store, data)?.required_science == science {
                wake_for_science(list, ctx, object, module, data)?;
            }
        }
    }
    Ok(())
}

/// `Player::attemptToPurchaseScience`.
pub(crate) fn attempt_to_purchase_science(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    science: ScienceType,
) -> io::Result<bool> {
    let p = &mut ctx.players.players[player];
    if !p.is_capable_of_purchasing_science(ctx.sciences, science) {
        return Ok(false);
    }
    let cost = ctx
        .sciences
        .find(science)
        .map_or(0, |i| i.purchase_point_cost);
    p.science_purchase_points = (p.science_purchase_points - cost).max(0);
    add_science(list, ctx, player, science)?;
    Ok(true)
}

/// `PUCStatus`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UplinkStatus {
    #[default]
    Idle,
    Charging,
    Preparing,
    AlmostReady,
    ReadyToFire,
    Packing,
}

/// `ParticleUplinkCannonUpdate`'s state. No attack is started (only a
/// command initiates one), so its laser and swath stay unborn.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Uplink {
    pub status: UplinkStatus,
    pub invalid_settings: bool,
    /// The object's module with its power, which `onObjectCreated`
    /// finds.
    pub special_power_module: Option<usize>,
}

/// `ParticleUplinkCannonUpdate::onObjectCreated`: without a power its
/// settings are invalid; otherwise it finds the object's special power
/// module for it (the first one whose power is the same). Its connector
/// and laser origin positions and its sounds are only the client's
/// effects'.
pub(crate) fn on_object_created(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    data: &ParticleUplinkCannonUpdateModuleData,
) -> io::Result<()> {
    let o = &mut list.objects[object];
    let found = data.special_power.as_ref().map(|name| {
        o.modules
            .iter()
            .position(|m| matches!(&m.state, ModuleState::SpecialPower(t) if &t.power == name))
    });
    let ModuleState::Uplink(uplink) = &mut o.modules[module].state else {
        unreachable!("a ParticleUplinkCannonUpdate");
    };
    match found {
        None => uplink.invalid_settings = true,
        Some(None) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "a particle cannon without its special power module",
            ))
        }
        Some(Some(m)) => uplink.special_power_module = Some(m),
    }
    Ok(())
}

/// `ParticleUplinkCannonUpdate::update`, every frame: nothing with
/// invalid settings, sold (a busy sold cannon's going idle and killing its
/// effects is not ported), under construction or effectively dead.
/// Otherwise its power's ready frame (now, when ready) less its ready
/// delay, then its antenna raising, then its charging time (in unsigned
/// frames) give its status: ready to fire, almost ready, preparing or
/// charging once each has come; before that an idle one stays idle, one
/// almost ready stays so, and one ready to fire (its timer reset) packs.
/// Each status sets its model conditions (unpacking, deployed or
/// packing); its sounds and the effects shown while the local player
/// sees it are the client's.
pub(crate) fn update_uplink(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &ParticleUplinkCannonUpdateModuleData,
) -> io::Result<u32> {
    let o = &list.objects[object];
    let ModuleState::Uplink(uplink) = &o.modules[module].state else {
        unreachable!("a ParticleUplinkCannonUpdate");
    };
    if uplink.invalid_settings {
        return Ok(UPDATE_SLEEP_NONE);
    }
    if o.status & OBJECT_STATUS_SOLD != 0 {
        if uplink.status != UplinkStatus::Idle {
            return Err(unsupported(
                "a sold particle cannon's effects are not ported",
            ));
        }
        return Ok(UPDATE_SLEEP_NONE);
    }
    if o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 || o.effectively_dead {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let controlling = controlling_player(list, ctx, object);
    let m = uplink.special_power_module.expect("a special power module");
    let ModuleState::SpecialPower(timer) = &o.modules[m].state else {
        unreachable!("a special power module");
    };
    let power = ctx
        .special_powers
        .find(&timer.power)
        .expect("a special power template");
    let now = ctx.frame;
    let player = &mut ctx.players.players[controlling];
    let ready = if timer.is_ready(power, Some(&mut *player), now)? {
        now
    } else {
        timer.ready_frame(power, Some(player), o.disabled_mask != 0, now)
    };
    let almost_ready = ready.wrapping_sub(data.ready_delay_frames);
    let raise_antenna = almost_ready.wrapping_sub(data.raise_antenna_frames);
    let begin_charge = raise_antenna.wrapping_sub(data.begin_charge_frames);
    let status = uplink.status;
    let new_status = if ready <= now {
        UplinkStatus::ReadyToFire
    } else if almost_ready <= now {
        UplinkStatus::AlmostReady
    } else if raise_antenna <= now {
        UplinkStatus::Preparing
    } else if begin_charge <= now {
        UplinkStatus::Charging
    } else if status == UplinkStatus::ReadyToFire {
        UplinkStatus::Packing
    } else {
        status
    };
    set_logical_status(list, object, module, new_status);
    Ok(UPDATE_SLEEP_NONE)
}

/// `ParticleUplinkCannonUpdate::setLogicalStatus`: the new status's
/// model conditions.
fn set_logical_status(list: &mut ObjectList, object: usize, module: usize, status: UplinkStatus) {
    let o = &mut list.objects[object];
    let ModuleState::Uplink(uplink) = &mut o.modules[module].state else {
        unreachable!("a ParticleUplinkCannonUpdate");
    };
    if uplink.status == status {
        return;
    }
    uplink.status = status;
    let (packing, unpacking, deployed) = (
        condition_bit("PACKING"),
        condition_bit("UNPACKING"),
        condition_bit("DEPLOYED"),
    );
    let (clear, set) = match status {
        UplinkStatus::Idle => (packing | unpacking | deployed, 0),
        UplinkStatus::Charging => (0, 0),
        UplinkStatus::Preparing => (packing | deployed, unpacking),
        UplinkStatus::AlmostReady | UplinkStatus::ReadyToFire => (packing | unpacking, deployed),
        UplinkStatus::Packing => (unpacking | deployed, packing),
    };
    o.module_conditions = (o.module_conditions & !clear) | set;
}

/// `MissileLauncherBuildingUpdate`'s `DoorStateType`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DoorState {
    #[default]
    Closed,
    Opening,
    Open,
    WaitingToClose,
    Closing,
}

/// `MissileLauncherBuildingUpdate`'s state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MissileLauncherState {
    pub door_state: DoorState,
    pub timeout_state: DoorState,
    pub timeout_frame: u32,
    pub special_power_module: Option<usize>,
}

/// `switchToState`: the door's model conditions, effects and sounds are
/// the client's. An opening door times out a frame before the power is
/// ready, and a closing door within half the time to it. Waiting to close
/// follows the power's use, and closing that wait, neither of which is
/// reached without firing; they are kept for when firing is ported.
fn switch_door(
    state: &mut MissileLauncherState,
    dst: DoorState,
    data: &MissileLauncherBuildingUpdateModuleData,
    ready_frame: u32,
    now: u32,
) {
    if state.door_state == dst {
        return;
    }
    match dst {
        DoorState::Closed => {
            state.timeout_frame = 0;
            state.timeout_state = DoorState::Closed;
        }
        DoorState::Opening => {
            state.timeout_frame = ready_frame.wrapping_sub(1);
            state.timeout_state = DoorState::Open;
        }
        DoorState::Open => {
            state.timeout_frame = 0;
            state.timeout_state = DoorState::Open;
        }
        DoorState::WaitingToClose => {
            state.timeout_frame = now + data.door_wait_open_time;
            state.timeout_state = DoorState::Closing;
        }
        DoorState::Closing => {
            state.timeout_frame = now + data.door_closing_time;
            let delta = ready_frame.wrapping_sub(now) as i32;
            let half = now.wrapping_add_signed(delta / 2);
            if state.timeout_frame > half {
                state.timeout_frame = half;
            }
            state.timeout_state = DoorState::Closed;
        }
    }
    state.door_state = dst;
}

/// `MissileLauncherBuildingUpdate::update`, every frame: nothing under
/// construction. It finds its power's module the first time, by the
/// power's template; a door past its timeout changes, one that is not open
/// when the power is ready pops open, and a closed one starts opening its
/// open time before the power will be ready.
pub(crate) fn update_missile_launcher(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &MissileLauncherBuildingUpdateModuleData,
) -> io::Result<u32> {
    let o = &list.objects[object];
    if o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let ModuleState::MissileLauncher(state) = &o.modules[module].state else {
        unreachable!("a MissileLauncherBuildingUpdate");
    };
    let mut state = state.clone();
    if state.special_power_module.is_none() {
        let wanted = data
            .special_power
            .as_deref()
            .and_then(|name| ctx.special_powers.find(name));
        state.special_power_module = wanted.and_then(|wanted| {
            o.modules.iter().position(
                |m| matches!(&m.state, ModuleState::SpecialPower(t) if t.power == wanted.name),
            )
        });
    }
    if let Some(m) = state.special_power_module {
        let controlling = controlling_player(list, ctx, object);
        let ModuleState::SpecialPower(timer) = &o.modules[m].state else {
            unreachable!("a special power module");
        };
        let power = ctx
            .special_powers
            .find(&timer.power)
            .expect("a special power template");
        let now = ctx.frame;
        let player = &mut ctx.players.players[controlling];
        let ready_frame = timer.ready_frame(power, Some(&mut *player), o.disabled_mask != 0, now);
        let when_to_start_opening = ready_frame.saturating_sub(data.door_open_time);
        if state.timeout_frame != 0 && now > state.timeout_frame {
            let dst = state.timeout_state;
            switch_door(&mut state, dst, data, ready_frame, now);
        }
        if state.door_state != DoorState::Open && timer.is_ready(power, Some(&mut *player), now)? {
            switch_door(&mut state, DoorState::Open, data, ready_frame, now);
        } else if state.door_state == DoorState::Closed && now >= when_to_start_opening {
            switch_door(&mut state, DoorState::Opening, data, ready_frame, now);
        }
    }
    let ModuleState::MissileLauncher(s) = &mut list.objects[object].modules[module].state else {
        unreachable!("a MissileLauncherBuildingUpdate");
    };
    *s = state;
    Ok(UPDATE_SLEEP_NONE)
}
