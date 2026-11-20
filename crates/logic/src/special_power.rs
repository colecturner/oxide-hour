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
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::{active_extent_hi, real_to_int_ceil, real_to_int_floor};
use crate::pathfind::{maximum_pathfind_extent, CellType, PATHFIND_CELL_SIZE_F};
use crate::player::{AiKind, Player, PlayerType};
use crate::terrain::ground_height;
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_core::fast_math::{x87_mul_ext, x87_sin_cos_ext};
use iron_dunes_core::name_key::NameKey;
use iron_dunes_data::command::COMMAND_OPTION_NAMES;
use iron_dunes_data::module::{
    CashHackSpecialPowerModuleData, MissileLauncherBuildingUpdateModuleData, ModuleData,
    OclSpecialPowerModuleData, ParticleUplinkCannonUpdateModuleData, SpecialPowerModuleData,
};
use iron_dunes_data::ocl::{DeliverPayloadNugget, OclNugget};
use iron_dunes_data::science::ScienceType;
use iron_dunes_data::special_power::{
    SpecialPowerStore, SpecialPowerTemplate, SPECIAL_POWER_NAMES,
};
use iron_dunes_data::thing::{GeometryInfo, GEOMETRY_NAMES};
use std::f32::consts::TAU;
use std::io;

/// `SKIRMISH_CENTER`, `SKIRMISH_FLANK` and `SKIRMISH_BACKDOOR`.
const SKIRMISH_CENTER: &[u8] = b"Center";
const SKIRMISH_FLANK: &[u8] = b"Flank";
const SKIRMISH_BACKDOOR: &[u8] = b"Backdoor";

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

/// The published `TheGlobalData->m_specialPowerViewObjectName`.
pub fn special_power_view_object_name() -> Vec<u8> {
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
    pub(crate) fn is_ready(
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
    pub(crate) fn ready_frame(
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

impl SpecialPowerTimer {
    /// `isReady` and `getReadyFrame` as `InGameUI`'s superweapon timers
    /// read them. A shared timer not yet started reads as ready now, the
    /// frame `getOrStartSpecialPowerReadyFrame` would start it at; the
    /// interface does not start it.
    pub fn public_timer(
        &self,
        power: &SpecialPowerTemplate,
        player: Option<&Player>,
        disabled: bool,
        now: u32,
    ) -> (bool, u32) {
        if power.shared_synced_timer {
            if let Some(player) = player {
                let frame = player.special_power_ready_frame(&power.name).unwrap_or(now);
                return (now >= frame, frame);
            }
        }
        let ready = self.paused_count == 0 && now >= self.available_on_frame;
        let frame = if self.paused_count > 0 || disabled {
            self.available_on_frame
                .wrapping_add(now.wrapping_sub(self.paused_on_frame))
        } else {
            self.available_on_frame
        };
        (ready, frame)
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
pub fn add_skill_points(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    delta: i32,
) -> io::Result<()> {
    let delta = real_to_int_ceil(ctx.players.players[player].skill_points_modifier * delta as f32);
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
    // `m_behaviors` holds no module yet (`ObjectList::modules_unmade`).
    if list.modules_unmade == Some(object) {
        return;
    }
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
pub(crate) fn find_farthest_edge_point(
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
        // `Sin`/`Cos` leave the extended result on the x87 stack for the
        // multiply (`PartitionManager::tryPosition`, `0x51f035`-`0x51f05f`).
        x87_mul_ext(dist, x87_sin_cos_ext(angle).1) + center[0],
        x87_mul_ext(dist, x87_sin_cos_ext(angle).0) + center[1],
    );
    let pos = [x, y, ground_height(ctx.terrain, x, y)];
    if (pos[2] - center[2]).abs() > 1e10 {
        return Ok(None);
    }
    if ctx.terrain.is_some_and(|t| t.is_cliff_cell(x, y)) {
        return Ok(None);
    }
    let cell = |v: f32| real_to_int_floor(v * crate::pathfind::INV_PATHFIND_CELL_SIZE_F);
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
/// the source object itself.
fn has_deliver_payload(ctx: &NewObjectContext<'_>, ocl: Option<NameKey>) -> bool {
    ocl.and_then(|key| ctx.ocls.lists.get(&key))
        .is_some_and(|ocl| {
            ocl.nuggets
                .iter()
                .any(|n| matches!(n, OclNugget::DeliverPayload(_)))
        })
}

/// `findSpecialPowerCompletionDie` on an object made by a delivery.
fn delivery_special_power_completion_die(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<usize> {
    (0..list.objects[object].modules.len()).find(|&module| {
        matches!(
            module_data(list, ctx, object, module),
            Some(ModuleData::SpecialPowerCompletionDie(_))
        )
    })
}

/// `DeliverPayloadNugget::create` with `createOwner == false`: the owner
/// object is the transport, so only the payloads (and any container) are
/// made, the owner's own `DeliverPayloadAIUpdate` runs the delivery, and
/// its `SpecialPowerCompletionDie` notes the power. The ordinary creation
/// path always makes a transport, so this form is kept apart.
fn create_deliver_payload_at_owner(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    nugget: &DeliverPayloadNugget,
    primary: usize,
    primary_at: [f32; 3],
    secondary: Option<[f32; 3]>,
) -> io::Result<Option<usize>> {
    let Some(secondary) = secondary else {
        return Ok(None);
    };
    let player = controlling_player(list, ctx, primary);
    let team = ctx.players.players[player].default_team;
    let (mut ccw, mut cw) = ([0.0_f32; 2], [0.0_f32; 2]);
    if nugget.formation_size > 1 {
        let mut dx = primary_at[0] - secondary[0];
        let mut dy = primary_at[1] - secondary[1];
        let length = (dx * dx + dy * dy).sqrt();
        dx /= length;
        dy /= length;
        let radians = 90.0_f32 * std::f32::consts::PI / 180.0;
        // The compiled code folds `dx*c + dy*-s + dx` into
        // `dx*(c + 1) - s*dy`, adding 1 to the extended cosine on the x87
        // stack; the sine is stored first (`0x60add7`-`0x60ae59`).
        let side = |radians: f32| {
            let s = iron_dunes_core::fast_math::x87_sin(radians);
            let (_, c) = x87_sin_cos_ext(radians);
            let c1 = c.add(iron_dunes_core::fast_math::X87Dd::ONE);
            let c1 = iron_dunes_core::fast_math::x87_round_to_f32(c1.hi, c1.lo);
            [dx * c1 - s * dy, dy * c1 + s * dx]
        };
        ccw = side(radians);
        cw = side(-radians);
    }
    for index in 0..nugget.formation_size {
        let multiplier = (index.div_ceil(2) as f32 * nugget.formation_spacing) as i32 as f32;
        let side = if index % 2 == 1 { ccw } else { cw };
        let offset = [side[0] * multiplier, side[1] * multiplier];
        let mut start = primary_at;
        start[0] += offset[0];
        start[1] += offset[1];
        let mut move_to = secondary;
        move_to[0] += offset[0];
        move_to[1] += offset[1];
        let mut target = secondary;
        target[0] += offset[0] * (1.0 - nugget.convergence_factor);
        target[1] += offset[1] * (1.0 - nugget.convergence_factor);
        if nugget.error_radius > 1.0 && index > 0 {
            let radius = ctx.random.real_f32(0.0, nugget.error_radius);
            let angle = ctx.random.real_f32(0.0, TAU);
            let (s, c) = x87_sin_cos_ext(angle);
            target[0] += x87_mul_ext(radius, c);
            target[1] += x87_mul_ext(radius, s);
        }
        let orient =
            iron_dunes_core::fast_math::x87_atan2(move_to[1] - start[1], move_to[0] - start[0]);
        if nugget.data.dist_to_target > 0.0 {
            let (s, c) = x87_sin_cos_ext(orient);
            start[0] -= x87_mul_ext(nugget.data.dist_to_target, c) * 1.5;
            start[1] -= x87_mul_ext(nugget.data.dist_to_target, s) * 1.5;
        }
        // `createOwner` false: `transport = primaryObj`, with none of the
        // new transport's position, orientation, producer or script status.
        let transport = primary;
        if let Some(die) = delivery_special_power_completion_die(list, ctx, transport) {
            let creator = if index == 0 {
                list.objects[primary].id
            } else {
                INVALID_ID
            };
            crate::death::set_special_power_completion_creator(list, transport, die, creator);
        }
        let Some(ai) = crate::pathfind::ai_module(list, transport) else {
            continue;
        };
        if !matches!(
            module_data(list, ctx, transport, ai),
            Some(ModuleData::DeliverPayloadAiUpdate(_))
        ) {
            continue;
        }
        crate::ai::deliver::deliver_payload(
            list,
            ctx,
            transport,
            ai,
            move_to,
            target,
            &nugget.data,
        )?;
        let container = (!nugget.put_in_container_name.is_empty())
            .then(|| ctx.things.find_index(&nugget.put_in_container_name))
            .flatten();
        for payload in &nugget.payload {
            let Some(template) = ctx.things.find_index(&payload.name) else {
                return Ok(None);
            };
            for i in 0..payload.count {
                let mut made = new_object(list, ctx, template, team, 0)?;
                set_position(list, ctx, made, start)?;
                list.objects[made].producer = list.objects[transport].id;
                // The first payload of the first formation member gets the
                // primary as its creator; every later one gets INVALID_ID.
                if let Some(die) = delivery_special_power_completion_die(list, ctx, made) {
                    let creator = if index == 0 && i == 0 {
                        list.objects[primary].id
                    } else {
                        INVALID_ID
                    };
                    crate::death::set_special_power_completion_creator(list, made, die, creator);
                }
                if let Some(container) = container {
                    let chute = new_object(list, ctx, container, team, 0)?;
                    set_position(list, ctx, chute, start)?;
                    if let Some(die) = delivery_special_power_completion_die(list, ctx, chute) {
                        let creator = if index == 0 && i == 0 {
                            list.objects[primary].id
                        } else {
                            INVALID_ID
                        };
                        crate::death::set_special_power_completion_creator(
                            list, chute, die, creator,
                        );
                    }
                    list.objects[chute].producer = list.objects[transport].id;
                    if let Some((module, data)) =
                        crate::parachute::parachute_module(list, ctx, chute)
                    {
                        if crate::parachute::is_valid_container_for(
                            list, ctx, chute, module, made, data,
                        ) {
                            crate::parachute::add_to_contain(list, ctx, chute, module, made)?;
                            made = chute;
                        }
                    } else {
                        return Err(unsupported(
                            "a delivery's container other than a parachute is not ported",
                        ));
                    }
                }
                crate::contain::add_to_transport(list, ctx, transport, made)?;
            }
        }
    }
    Ok(None)
}

/// `ObjectCreationList::createInternal` with `createOwner == false`: each
/// nugget in list order, a delivery with the owner as its transport and
/// every other nugget through the base `create(..., Bool createOwner, ...)`,
/// which forwards to its location form with `INVALID_ANGLE`
/// (`ea-ObjectCreationList.cpp:122-125`, `:1533-1545`). The first object
/// made is returned.
fn ocl_create_at_owner(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    ocl: Option<NameKey>,
    primary: usize,
    primary_at: [f32; 3],
    secondary: Option<[f32; 3]>,
) -> io::Result<Option<usize>> {
    let Some(ocl) = ocl.and_then(|key| ctx.ocls.lists.get(&key)) else {
        return Ok(None);
    };
    let mut first = None;
    for nugget in &ocl.nuggets {
        let made = match nugget {
            OclNugget::DeliverPayload(nugget) => {
                create_deliver_payload_at_owner(list, ctx, nugget, primary, primary_at, secondary)?
            }
            other => {
                crate::ocl::create_nugget_at(list, ctx, other, primary, primary_at, secondary)?
            }
        };
        if first.is_none() {
            first = made;
        }
    }
    Ok(first)
}

/// `OCLSpecialPower::doSpecialPowerAtLocation`: the disabled check, the
/// optional passable adjustment, the base `SpecialPowerModule` action (its
/// paused gate still lets the OCL run afterwards) and the creation at the
/// module's `CreateLocation`. `OCLSpecialPower::doSpecialPower` has no
/// target: it skips the adjustment and `CreateLocation`, and creates at
/// the source with `createOwner` false (`locationless`). The creation's
/// angle is the caller's (`None` is `INVALID_ANGLE`, which the creation
/// nugget turns into zero; only the dispatcher's force-location form passes
/// a real one).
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
        ocl_create_at_owner(list, ctx, ocl, object, creation, Some(target))?;
    } else {
        crate::ocl::create_at(list, ctx, ocl, object, creation, Some(target), angle)?;
    }
    Ok(())
}

/// The object's `ParticleUplinkCannonUpdate` module for a power, if it has
/// one.
fn find_uplink_module<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
    power: &[u8],
) -> Option<(usize, &'a ParticleUplinkCannonUpdateModuleData)> {
    (0..list.objects[object].modules.len()).find_map(|m| {
        let data = module_data(list, ctx, object, m)?;
        match data {
            ModuleData::ParticleUplinkCannonUpdate(d)
                if d.special_power.as_deref() == Some(power) =>
            {
                Some((m, d))
            }
            _ => None,
        }
    })
}

/// Whether the object's timer for the power is paused.
fn power_is_paused(list: &ObjectList, object: usize, power: &[u8]) -> bool {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::SpecialPower(timer) if timer.power == power => Some(timer),
            _ => None,
        })
        .is_some_and(|timer| timer.paused_count > 0)
}

/// `SpecialPowerModule::initiateIntentToDoSpecialPower`'s walk of the
/// behavior modules: every `SpecialPowerUpdateInterface` module whose
/// science test passes is offered the intent, and the walk stops at the
/// first success, as the original's break does (`SpectreGunshipUpdate`,
/// `SpectreGunshipDeploymentUpdate` and `MissileLauncherBuildingUpdate` are
/// the ported ones). The location is the caller's, and a module that reads
/// a null one is an explicit stop.
/// After the walk, whatever it found, the controlling player's academy
/// stats record the power used.
fn initiate_intent_to_do_special_power(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    target_pos: Option<[f32; 3]>,
    command_options: u32,
) -> io::Result<()> {
    offer_intent(list, ctx, object, power, target_pos, command_options)?;
    let classification = ctx
        .special_powers
        .find(power)
        .map_or(0, |t| t.academy_classification);
    let player = controlling_player(list, ctx, object);
    if let Some(stats) = crate::academy::stats(ctx, player) {
        stats.record_special_power_used(classification);
    }
    Ok(())
}

/// [`initiate_intent_to_do_special_power`]'s walk.
fn offer_intent(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    target_pos: Option<[f32; 3]>,
    command_options: u32,
) -> io::Result<()> {
    let now = ctx.frame;
    let player = controlling_player(list, ctx, object);
    for module in 0..list.objects[object].modules.len() {
        let Some(data) = module_data(list, ctx, object, module) else {
            continue;
        };
        let handled = match data {
            ModuleData::MissileLauncherBuildingUpdate(d) => {
                if d.special_power.as_deref() != Some(power) {
                    false
                } else {
                    let o = &mut list.objects[object];
                    let ModuleState::MissileLauncher(state) = &mut o.modules[module].state else {
                        unreachable!("a MissileLauncherBuildingUpdate");
                    };
                    // `DOOR_WAITING_TO_CLOSE` times out from
                    // `DoorWaitOpenTime` alone; `switchToState` reads the
                    // ready frame only for the opening and closing states,
                    // so this placeholder is never read.
                    if switch_door(
                        state,
                        &mut o.module_conditions,
                        DoorState::WaitingToClose,
                        d,
                        0,
                        now,
                    ) {
                        door_feedback(list, object, d, DoorState::WaitingToClose);
                    }
                    true
                }
            }
            ModuleData::SpectreGunshipDeploymentUpdate(d) => {
                crate::spectre::passes_science_test(ctx, player, d.extra_required_science)
                    && crate::spectre::deployment_initiate_intent(
                        list,
                        ctx,
                        object,
                        module,
                        d,
                        power,
                        target_pos,
                        command_options,
                    )?
            }
            ModuleData::SpectreGunshipUpdate(d) => crate::spectre::gunship_initiate_intent(
                list,
                ctx,
                object,
                module,
                d,
                power,
                target_pos,
                command_options,
            )?,
            _ => false,
        };
        if handled {
            return Ok(());
        }
    }
    Ok(())
}

/// `SpecialPowerModule::doSpecialPower`'s common action: while the timer is
/// not paused, tell the object's special ability for the power, if any, and
/// then trigger the power unless its update module starts the attack. The
/// location is the caller's: none for the location-less form, the object's
/// position for the at-object form, and the target for the location form.
#[allow(clippy::too_many_arguments)]
fn base_do_special_power(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    timer: usize,
    power: &[u8],
    module: &SpecialPowerModuleData,
    target: Option<usize>,
    location: Option<[f32; 3]>,
) -> io::Result<()> {
    let ModuleState::SpecialPower(state) = &list.objects[object].modules[timer].state else {
        unreachable!("a special power module");
    };
    if state.paused_count != 0 {
        return Ok(());
    }
    if let Some((at, ability)) = crate::special_ability::module_for_power(list, ctx, object, power)
    {
        crate::special_ability::initiate_intent(list, ctx, object, at, ability, target, location)?;
    }
    if !module.update_module_starts_attack {
        mark_triggered_at(list, ctx, object, power, location)?;
    }
    Ok(())
}

/// `Object::reloadAllAmmo(TRUE)` through `WeaponSet::reloadAllAmmo`:
/// every weapon in the set loads a whole clip now. A set whose template
/// shares its reload time reloads a full clip too, as the original's
/// `reloadWithBonus(source, bonus, true)` does.
fn reload_all_ammo_now(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize) {
    // The original object's constructor has already made the weapon set;
    // the port loads it lazily, so a direct power use loads it here.
    crate::ai::attack::update_weapon_set(list, ctx, object);
    let now = ctx.frame;
    let shared = {
        let o = &list.objects[object];
        let thing = &ctx.things.templates[o.template];
        o.weapon_set
            .set
            .is_some_and(|s| thing.weapon_sets[s].share_weapon_reload_time)
    };
    for weapon in list.objects[object].weapon_set.weapons.iter_mut().flatten() {
        if let Some(template) = ctx.weapons.get(weapon.template) {
            weapon.load_ammo_now(template, now, shared);
        }
    }
    if shared {
        // `reloadWithBonus` gives every weapon of a shared set the reloading
        // weapon's next shot frame. All are now, so the status is all that
        // differs from `loadAmmoNow`'s own state.
        for weapon in list.objects[object].weapon_set.weapons.iter_mut().flatten() {
            weapon.status = crate::weapon::WeaponStatus::ReloadingClip;
            weapon.when_we_can_fire_again = now;
        }
    }
}

/// `FireWeaponPower`'s extension after the base action: reload every
/// weapon, then tell the AI to attack with `MaxShotsToFire`. A target
/// object takes the object form; otherwise the position form uses `pos`,
/// or the source's own position for the location-less form, which is the
/// community tree's fix for the original's null position. The turrets
/// follow the object form; the position form's current-weapon turret is
/// taken by `ai_attack_position` itself.
fn fire_weapon_power_action(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    target: Option<usize>,
    pos: Option<[f32; 3]>,
    max_shots: u32,
) -> io::Result<()> {
    reload_all_ammo_now(list, ctx, object);
    let Some(module) = (0..list.objects[object].modules.len()).find(|&module| {
        matches!(
            list.objects[object].modules[module].state,
            ModuleState::Ai(_)
        )
    }) else {
        return Ok(());
    };
    if let Some(target) = target {
        crate::ai::attack::ai_attack_object_with_max_shots(
            list,
            ctx,
            object,
            module,
            target,
            max_shots as i32,
            crate::module::CommandSource::Ai,
        )?;
        for slot in 0..2 {
            crate::ai::set_turret_target(list, ctx, object, module, slot, Some(target));
        }
    } else {
        let pos = pos.unwrap_or(list.objects[object].position);
        crate::ai::chase::ai_attack_position(
            list,
            ctx,
            object,
            module,
            pos,
            max_shots as i32,
            crate::module::CommandSource::Ai,
        )?;
        // `FireWeaponPower` orders every turret to the position immediately,
        // even the ones `ai_attack_position` did not take while approaching.
        for slot in 0..2 {
            crate::ai::attack::set_turret_target_position(list, ctx, object, module, slot);
        }
    }
    Ok(())
}

/// `BaikonurLaunchPower::doSpecialPowerAtLocation`'s detonation: the
/// template's object on the source object's team at the location. A name
/// that does not resolve, or a source without a team, makes none.
fn create_baikonur_detonation(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    data: &iron_dunes_data::module::BaikonurLaunchPowerModuleData,
    loc: [f32; 3],
) -> io::Result<()> {
    let Some(template) = ctx.things.find_index(&data.detonation_object) else {
        return Ok(());
    };
    let Some(team) = list.objects.get(object).map(|source| source.team) else {
        return Ok(());
    };
    if team >= ctx.teams.teams.len() {
        return Ok(());
    }
    let detonation = new_object(list, ctx, template, Some(team), 0)?;
    set_position(list, ctx, detonation, loc)?;
    Ok(())
}

/// `Object::getSpecialPowerModule` of the power, `doSpecialPowerAtLocation`
/// of what it finds. `CleanupAreaPower`, `CashHackSpecialPower` and
/// `DefectorSpecialPower` (which only allow objects), `OCLSpecialPower`,
/// including its view object, `BaikonurLaunchPower` and
/// `ParticleUplinkCannonUpdate` are ported; the other subclasses remain
/// stops. Every caller passes `COMMAND_FIRED_BY_SCRIPT` in the original, so
/// this form does too; the command button's own options only matter to
/// modules that read them.
pub fn do_special_power_at_location(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    pos: [f32; 3],
) -> io::Result<()> {
    do_special_power_at_location_with_options(
        list,
        ctx,
        object,
        power,
        pos,
        crate::particle_uplink::COMMAND_FIRED_BY_SCRIPT,
    )
}

/// [`do_special_power_at_location`] with explicit command options.
pub fn do_special_power_at_location_with_options(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    pos: [f32; 3],
    options: u32,
) -> io::Result<()> {
    do_special_power_at_location_with_options_and_angle(
        list, ctx, object, power, pos, None, options,
    )
}

/// `Object::doSpecialPowerAtLocation` and
/// `SpecialPowerModule::doSpecialPowerAtLocation`: the caller's `angle` reaches
/// only the modules whose override uses it, which in retail 1.04 is
/// `OCLSpecialPower` (for the created objects' orientation); every other
/// ported module ignores it, as their overrides only forward it to the base.
pub fn do_special_power_at_location_with_options_and_angle(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    pos: [f32; 3],
    angle: Option<f32>,
    options: u32,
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
    let Some((timer, data)) = found else {
        return Ok(());
    };
    let module = data
        .special_power_module()
        .expect("the object's special power module");
    // `Object::doSpecialPowerAtLocation` returns before the module while
    // the object is disabled.
    if list.objects[object].disabled_mask != 0 {
        return Ok(());
    }
    // `SpecialPowerModule::doSpecialPowerAtLocation` tells its update
    // modules of the intent before it triggers. Only a module whose
    // override calls the base location form does so; `CleanupAreaPower`,
    // `CashHackSpecialPower` and `DefectorSpecialPower` return before it.
    if !power_is_paused(list, object, power)
        && !matches!(
            data,
            ModuleData::CleanupAreaPower(_)
                | ModuleData::CashHackSpecialPower(_)
                | ModuleData::DefectorSpecialPower(_)
        )
    {
        initiate_intent_to_do_special_power(list, ctx, object, power, Some(pos), options)?;
    }
    if let Some((uplink, uplink_data)) = find_uplink_module(list, ctx, object, power) {
        if list.objects[object].disabled_mask != 0 || power_is_paused(list, object, power) {
            return Ok(());
        }
        if crate::particle_uplink::initiate_intent(
            list,
            ctx,
            object,
            uplink,
            uplink_data,
            None,
            Some(pos),
            None,
            options,
        )? {
            // `SpecialPowerModule::doSpecialPowerAtLocation` triggers the
            // power a second time only when its update module does not
            // start the attack itself.
            if !module.update_module_starts_attack {
                mark_triggered_at(list, ctx, object, power, Some(pos))?;
            }
            return Ok(());
        }
    }
    match data {
        ModuleData::CleanupAreaPower(d) => {
            crate::heal::set_cleanup_area_parameters(list, ctx, object, pos, d.cleanup_move_range)
        }
        ModuleData::OclSpecialPower(d) => {
            ocl_do_special_power_at_location(list, ctx, object, timer, power, d, pos, angle, false)
        }
        ModuleData::CashHackSpecialPower(_) => Ok(()),
        ModuleData::DefectorSpecialPower(_) => Ok(()),
        ModuleData::BaikonurLaunchPower(d) => {
            // `BaikonurLaunchPower::doSpecialPowerAtLocation` extends the
            // base with the detonation; the base may decline while paused,
            // but the detonation is still made.
            base_do_special_power(list, ctx, object, timer, power, &d.power, None, Some(pos))?;
            create_baikonur_detonation(list, ctx, object, d, pos)
        }
        ModuleData::FireWeaponPower(d) => {
            // `FireWeaponPower::doSpecialPowerAtLocation` calls the base,
            // reloads, then attacks the location.
            base_do_special_power(list, ctx, object, timer, power, &d.power, None, Some(pos))?;
            fire_weapon_power_action(list, ctx, object, None, Some(pos), d.max_shots_to_fire)
        }
        // These inherit the base location form unchanged.
        ModuleData::SpecialPower(_)
        | ModuleData::SpyVisionSpecialPower(_)
        | ModuleData::CashBountyPower(_) => {
            base_do_special_power(list, ctx, object, timer, power, module, None, Some(pos))
        }
        _ => unreachable!("a special power module"),
    }
}

/// `Object::doSpecialPowerUsingWaypoints` through `SpecialPowerModule`'s
/// module method. Only `ParticleUplinkCannonUpdate` gives a waypoint path a
/// meaning; every other module inherits the base waypoint form, which
/// tells its update modules and triggers the power with no location. Every
/// original caller adds `COMMAND_FIRED_BY_SCRIPT` to the button's options,
/// so this form does too.
pub fn do_special_power_using_waypoints(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    waypoint: usize,
) -> io::Result<()> {
    do_special_power_using_waypoints_with_options(
        list,
        ctx,
        object,
        power,
        waypoint,
        crate::particle_uplink::COMMAND_FIRED_BY_SCRIPT,
    )
}

/// [`do_special_power_using_waypoints`] with explicit command options.
pub fn do_special_power_using_waypoints_with_options(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    waypoint: usize,
    options: u32,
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
    let Some((timer, data)) = found else {
        return Ok(());
    };
    let module = data
        .special_power_module()
        .expect("the object's special power module");
    // `SpecialPowerModule::doSpecialPowerUsingWaypoints` returns while its
    // object is disabled or its timer is paused.
    if list.objects[object].disabled_mask != 0 || power_is_paused(list, object, power) {
        return Ok(());
    }
    initiate_intent_to_do_special_power(list, ctx, object, power, None, options)?;
    if let Some((uplink, uplink_data)) = find_uplink_module(list, ctx, object, power) {
        if crate::particle_uplink::initiate_intent(
            list,
            ctx,
            object,
            uplink,
            uplink_data,
            None,
            None,
            Some(waypoint),
            options,
        )? {
            // The base's waypoint form triggers with no location; the
            // uplink starts the attack itself.
            if !module.update_module_starts_attack {
                mark_triggered_at(list, ctx, object, power, None)?;
            }
            return Ok(());
        }
    }
    base_do_special_power(list, ctx, object, timer, power, module, None, None)
}

/// Whether the power's name is `name` in the retail enumeration.
fn is_special_power(power: &SpecialPowerTemplate, name: &str) -> bool {
    SPECIAL_POWER_NAMES.get(power.power_type) == Some(&name)
}

/// `SpecialPowerModule::isReady` for the object's first module of the power.
/// `SpecialPowerTimer::is_ready` is private to this module, so the scripted
/// actions ask through here.
fn module_is_ready(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &SpecialPowerTemplate,
) -> io::Result<bool> {
    let Some(timer) = list.objects[object]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            ModuleState::SpecialPower(timer) if timer.power == power.name => Some(timer),
            _ => None,
        })
    else {
        return Ok(false);
    };
    let player = controlling_player(list, ctx, object);
    let now = ctx.frame;
    timer.is_ready(power, Some(&mut ctx.players.players[player]), now)
}

/// `ActionManager::canDoSpecialPower` with `checkSourceRequirements` true,
/// the gate `AIGroup::groupDoSpecialPower` puts before each member's
/// `doSpecialPower` (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/AI/AIGroup.cpp:2660`,
/// `.../Common/RTS/ActionManager.cpp`): the object must have a module of
/// the power's type (`Object::hasSpecialPower`, the `m_specialPowerBits`
/// its modules set at construction), a module for the power itself that
/// is fully charged (`getPercentReady() >= 1`), and the power must be one
/// of the kinds that need no target. A power used once is therefore not
/// used again by a second click before it has recharged.
pub(crate) fn can_do_special_power_from_player(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
) -> io::Result<bool> {
    let Some(template) = ctx.special_powers.find(power).cloned() else {
        return Ok(false);
    };
    if !has_special_power_type(list, ctx, object, &template) {
        return Ok(false);
    }
    if !module_charged(list, ctx, object, &template)? {
        return Ok(false);
    }
    Ok(matches!(
        SPECIAL_POWER_NAMES.get(template.power_type).copied(),
        Some(
            "SPECIAL_REMOTE_CHARGES"
                | "SPECIAL_CIA_INTELLIGENCE"
                | "SPECIAL_COMMUNICATIONS_DOWNLOAD"
                | "SPECIAL_DETONATE_DIRTY_NUKE"
                | "SPECIAL_CHANGE_BATTLE_PLANS"
                | "SPECIAL_LAUNCH_BAIKONUR_ROCKET"
        )
    ))
}

/// `Object::hasSpecialPower(spTemplate->getSpecialPowerType())`: one of the
/// object's special-power modules is of the power's type.
fn has_special_power_type(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    template: &SpecialPowerTemplate,
) -> bool {
    (0..list.objects[object].modules.len()).any(|m| {
        module_data(list, ctx, object, m)
            .and_then(ModuleData::special_power_module)
            .and_then(|data| data.special_power.as_deref())
            .and_then(|name| ctx.special_powers.find(name))
            .is_some_and(|t| t.power_type == template.power_type)
    })
}

/// `getSpecialPowerModule(spTemplate)` and its `getPercentReady() >= 1`
/// (which starts a shared power's player frame); false without a module.
fn module_charged(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    template: &SpecialPowerTemplate,
) -> io::Result<bool> {
    let Some(timer) = list.objects[object]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            ModuleState::SpecialPower(timer) if timer.power == template.name => Some(timer),
            _ => None,
        })
    else {
        return Ok(false);
    };
    let player = controlling_player(list, ctx, object);
    let now = ctx.frame;
    Ok(timer.percent_ready(template, Some(&mut ctx.players.players[player]), now)? >= 1.0)
}

/// Whether the object has a module for the power itself
/// (`getSpecialPowerModule(spTemplate) != NULL`).
fn has_power_module(list: &ObjectList, object: usize, power: &[u8]) -> bool {
    list.objects[object]
        .modules
        .iter()
        .any(|module| matches!(&module.state, ModuleState::SpecialPower(t) if t.power == power))
}

/// `AIGroup::groupDoSpecialPowerAtLocation`'s gate for one member past the
/// science check (`AIGroup.cpp:2705-2710`): the object needs a module for
/// the power, and `ActionManager::canDoSpecialPowerAtLocation` with
/// `CMD_FROM_PLAYER` and `checkSourceRequirements` (`ActionManager.cpp:1460`)
/// must pass: a module of the power's type, fully charged
/// (`getPercentReady() >= 1`), then the kind's location rules. A power
/// fired once is refused until it has recharged.
pub(crate) fn can_do_special_power_at_location_from_player(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    pos: [f32; 3],
) -> io::Result<bool> {
    let Some(template) = ctx.special_powers.find(power).cloned() else {
        return Ok(false);
    };
    if !has_power_module(list, object, power) {
        return Ok(false);
    }
    if !has_special_power_type(list, ctx, object, &template) {
        return Ok(false);
    }
    if !module_charged(list, ctx, object, &template)? {
        return Ok(false);
    }
    crate::client_action::location_target_allowed(list, ctx, object, pos, &template)
}

/// `AIGroup::groupDoSpecialPowerAtObject`'s gate for one member past the
/// science check (`AIGroup.cpp:2745-2748`):
/// `ActionManager::canDoSpecialPowerAtObject` with `CMD_FROM_PLAYER`
/// (`ActionManager.cpp:1582`), in its order: the power's type, a live
/// target, a fully charged module, then the shroud and the kind's target
/// rules.
pub(crate) fn can_do_special_power_at_object_from_player(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    target: usize,
) -> io::Result<bool> {
    let Some(template) = ctx.special_powers.find(power).cloned() else {
        return Ok(false);
    };
    if !has_power_module(list, object, power) {
        return Ok(false);
    }
    if !has_special_power_type(list, ctx, object, &template) {
        return Ok(false);
    }
    if list.objects[target].effectively_dead {
        return Ok(false);
    }
    if !module_charged(list, ctx, object, &template)? {
        return Ok(false);
    }
    Ok(crate::client_action::object_target_allowed(
        list, ctx, object, target, &template,
    ))
}

/// `SpecialPowerModule::getPercentReady() >= 1.0` for the object's timer of
/// `power`, the check `ActionManager::canDoSpecialPowerAtObject` makes
/// before a hunted ability may start. A missing timer is not ready.
pub(crate) fn module_fully_ready(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
) -> io::Result<bool> {
    let Some(template) = ctx.special_powers.find(power).cloned() else {
        return Ok(false);
    };
    module_is_ready(list, ctx, object, &template)
}

/// `Thing::isKindOf` over the object's template.
fn object_is_kind_of(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    name: &str,
) -> bool {
    crate::game_logic::is_kind_of(&ctx.things.templates[list.objects[object].template], name)
}

/// `AIPlayer::getPlayerStructureBounds`: the low and high corners of every
/// structure on the player's teams, all zero when it has none. The original's
/// `objBounds` is filled from those same structures, so its final
/// `if (!firstStructure)` assignment repeats the same bounds and changes
/// nothing.
fn player_structure_bounds(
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
                if !object_is_kind_of(list, ctx, member, "STRUCTURE") {
                    continue;
                }
                let [x, y, _] = list.objects[member].position;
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

/// `TerrainLogic::getClosestWaypointOnPath`: the first strictly closest of
/// the waypoints whose label matches, in the list's order; none without
/// terrain or a label.
fn closest_waypoint_location(
    ctx: &NewObjectContext<'_>,
    pos: [f32; 2],
    label: &[u8],
) -> Option<[f32; 3]> {
    if label.is_empty() {
        return None;
    }
    let terrain = ctx.terrain?;
    let mut closest: Option<(usize, f32)> = None;
    for (i, way) in terrain.waypoints.iter().enumerate() {
        if !way
            .path_labels
            .iter()
            .any(|path| path.eq_ignore_ascii_case(label))
        {
            continue;
        }
        let dx = way.location[0] - pos[0];
        let dy = way.location[1] - pos[1];
        let dist = dx * dx + dy * dy;
        if closest.is_none_or(|(_, best)| dist < best) {
            closest = Some((i, dist));
        }
    }
    closest.map(|(i, _)| terrain.waypoints[i].location)
}

/// `AIPlayer::getPlayerSuperweaponValue`: the cash value of the player's
/// objects within the radius. A sneak attack sees defenses and military
/// units as extremely undesirable; other powers see every object as value,
/// except aircraft flying above the terrain.
fn get_player_superweapon_value(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    center: [f32; 2],
    mut radius: f32,
    include_military_units: bool,
) -> io::Result<i32> {
    if radius < 4.0 * PATHFIND_CELL_SIZE_F {
        radius = 4.0 * PATHFIND_CELL_SIZE_F;
    }
    if player >= ctx.players.players.len() {
        return Ok(0);
    }
    let mut cash = 0.0f32;
    let rad_sqr = radius * radius;
    let prototypes = ctx.players.players[player].team_prototypes.clone();
    for prototype in prototypes {
        let instances = ctx.teams.prototypes[prototype].instances.clone();
        for team in instances {
            let members = ctx.teams.teams[team].members.clone();
            for member in members {
                let object = &list.objects[member];
                let template = object.template;
                let pos = object.position;
                let thing = &ctx.things.templates[template];
                let aircraft = kind_of!(thing, "AIRCRAFT");
                let base_defense = kind_of!(thing, "FS_BASE_DEFENSE");
                let tech_base_defense = kind_of!(thing, "TECH_BASE_DEFENSE");
                let vehicle = kind_of!(thing, "VEHICLE");
                let infantry = kind_of!(thing, "INFANTRY");
                let dozer = kind_of!(thing, "DOZER");
                let harvester = kind_of!(thing, "HARVESTER");
                let command_center = kind_of!(thing, "COMMANDCENTER");
                let superweapon = kind_of!(thing, "FS_SUPERWEAPON");

                let mut apply_negative = false;
                if !include_military_units {
                    if base_defense
                        || tech_base_defense
                        || ((vehicle || infantry) && !dozer && !harvester)
                    {
                        apply_negative = true;
                    }
                } else if aircraft
                    && crate::ai::chase::is_significantly_above_terrain(list, ctx, member)
                {
                    // Don't target flying aircraft; one on its airstrip is
                    // still a target.
                    continue;
                }
                let dx = center[0] - pos[0];
                let dy = center[1] - pos[1];
                if dx * dx + dy * dy < rad_sqr {
                    let dist = (dx * dx + dy * dy).sqrt();
                    let factor = 1.0 - dist / (2.0 * radius);
                    let mut value =
                        crate::ai_player::calc_cost_to_build(ctx, player, template) as f32;
                    if command_center {
                        value = if include_military_units {
                            // `value / 10`: retail multiplies by `0.1f`
                            // (0x773791, 0x7737bc).
                            value * 0.1
                        } else {
                            value * 5.0
                        };
                    }
                    if superweapon {
                        value = if include_military_units {
                            // `value / 10`: retail multiplies by `0.1f`
                            // (0x773791, 0x7737bc).
                            value * 0.1
                        } else {
                            value * 5.0
                        };
                    }
                    if apply_negative {
                        cash -= factor * value * 5.0;
                    } else {
                        cash += factor * value;
                    }
                }
            }
        }
    }
    // The original returns this `Int` from a `Real`, truncating toward zero.
    Ok(cash as i32)
}

/// `AISkirmishPlayer::computeSuperweaponTarget` for the cluster mines: mine
/// an entrance to our base, choosing the center, flank or backdoor with one
/// 0..2 draw and using the player's start index to name the path.
fn compute_cluster_mines_target(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    enemy: usize,
) -> [f32; 3] {
    let (base_center, base_radius, start_index) = {
        let ai = ctx.players.players[player]
            .ai
            .as_ref()
            .expect("a computer player");
        (
            ai.base_center,
            ai.base_radius,
            ctx.players.players[player].mp_start_index,
        )
    };
    let mode = ctx.random.inclusive_i32(0, 2);
    let mut label = match mode {
        1 => SKIRMISH_FLANK.to_vec(),
        2 => SKIRMISH_BACKDOOR.to_vec(),
        _ => SKIRMISH_CENTER.to_vec(),
    };
    label.extend_from_slice(start_index.wrapping_add(1).to_string().as_bytes());
    let goal = closest_waypoint_location(ctx, base_center, &label).unwrap_or_else(|| {
        let (lo, hi) = player_structure_bounds(list, ctx, enemy);
        [
            lo[0] + (hi[0] - lo[0]) / 2.0,
            lo[1] + (hi[1] - lo[1]) / 2.0,
            0.0,
        ]
    });
    let mut offset = [goal[0] - base_center[0], goal[1] - base_center[1]];
    let length = (offset[0] * offset[0] + offset[1] * offset[1]).sqrt();
    if length != 0.0 {
        offset[0] /= length;
        offset[1] /= length;
    }
    let x = base_center[0] + offset[0] * base_radius;
    let y = base_center[1] + offset[1] * base_radius;
    [x, y, ground_height(ctx.terrain, x, y)]
}

/// `AIPlayer::computeSuperweaponTarget`: the valuable place to fire a
/// superweapon. The cluster mines use the skirmish override. The coarse
/// 10x10 grid draws its iteration direction only after the enemy and power
/// exist; the fine 11x11 grid keeps retail's `(x-5)` for both coordinates.
/// The original leaves `bestPos` and `veryBestPos` unset when no cell has a
/// positive value; this port starts them at zero so a degenerate search is
/// deterministic, while still using `cash > -1` as success.
fn compute_superweapon_target(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    power: &SpecialPowerTemplate,
    enemy: usize,
    mut weapon_radius: f32,
) -> io::Result<Option<[f32; 3]>> {
    // `Player::computeSuperweaponTarget` has no AI to ask.
    let Some(ai_kind) = ctx.players.players[player].ai.as_ref().map(|ai| ai.kind) else {
        return Ok(None);
    };
    if ai_kind == AiKind::Skirmish
        && (is_special_power(power, "SPECIAL_CLUSTER_MINES")
            || is_special_power(power, "NUKE_SPECIAL_CLUSTER_MINES"))
    {
        return Ok(Some(compute_cluster_mines_target(list, ctx, player, enemy)));
    }

    let (mut lo, mut hi) = player_structure_bounds(list, ctx, enemy);
    if hi[0] == 0.0 && lo[0] == 0.0 && hi[1] == 0.0 && lo[1] == 0.0 {
        // Degenerate bounds because he has no buildings. Don't give up;
        // scan the whole map for the leftovers.
        let extent = active_extent_hi(list.partition.active_boundary, ctx.terrain);
        lo = [0.0; 2];
        hi = extent;
    }
    if weapon_radius < 1.0 {
        weapon_radius = 1.0;
    }
    lo[0] += weapon_radius;
    hi[0] -= weapon_radius;
    if hi[0] < lo[0] {
        let middle = (hi[0] + lo[0]) / 2.0;
        hi[0] = middle;
        lo[0] = middle;
    }
    if hi[1] < lo[1] {
        let middle = (hi[1] + lo[1]) / 2.0;
        hi[1] = middle;
        lo[1] = middle;
    }
    let width = hi[0] - lo[0];
    let height = hi[1] - lo[1];
    let mut x_count = real_to_int_ceil(width / weapon_radius) + 1;
    let mut y_count = real_to_int_ceil(height / weapon_radius) + 1;
    if x_count > 10 {
        x_count = 10;
    }
    if y_count > 10 {
        y_count = 10;
    }

    let target_military_units = !is_special_power(power, "SPECIAL_SNEAK_ATTACK");
    let (x_delta, y_delta, x_start, y_start) = match ctx.random.inclusive_i32(1, 4) {
        1 => (1, 1, 0, 0),
        2 => (-1, 1, x_count, 0),
        3 => (1, -1, 0, y_count),
        _ => (-1, -1, x_count, y_count),
    };
    let mut cash = -1;
    let mut best_pos = [0.0; 3];
    let mut x_index = x_start;
    for _ in 0..x_count {
        let mut y_index = y_start;
        for _ in 0..y_count {
            let pos = [
                lo[0] + (width * x_index as f32) / x_count as f32,
                lo[1] + (height * y_index as f32) / y_count as f32,
                0.0,
            ];
            let current = get_player_superweapon_value(
                list,
                ctx,
                enemy,
                [pos[0], pos[1]],
                2.0 * weapon_radius,
                target_military_units,
            )?;
            if current > cash {
                cash = current;
                best_pos = pos;
            }
            y_index += y_delta;
        }
        x_index += x_delta;
    }

    // Fine tune that position by looking at an even smaller radius. Retail
    // uses `(x-5)` for `pos.y` too; keep the quirk.
    let mut very_best_pos = [0.0; 3];
    cash = -1;
    let mut count = 0;
    // `weaponRadius/10`: retail multiplies by `0.1f` (0x7734f9).
    let step = weapon_radius * 0.1;
    for x in 0..11 {
        for _ in 0..11 {
            let offset = (x - 5) as f32 * step;
            let pos = [best_pos[0] + offset, best_pos[1] + offset, 0.0];
            let current = get_player_superweapon_value(
                list,
                ctx,
                enemy,
                [pos[0], pos[1]],
                weapon_radius,
                target_military_units,
            )?;
            if current > cash {
                cash = current;
                very_best_pos = pos;
                count = 1;
            } else if current == cash {
                very_best_pos[0] += pos[0];
                very_best_pos[1] += pos[1];
                count += 1;
            }
        }
    }
    if count > 1 {
        very_best_pos[0] /= count as f32;
        very_best_pos[1] /= count as f32;
    }
    very_best_pos[2] = ground_height(ctx.terrain, very_best_pos[0], very_best_pos[1]);
    if cash > -1 {
        Ok(Some(very_best_pos))
    } else {
        Ok(None)
    }
}

/// The module's `getReferenceThingTemplate`: only `OCLSpecialPower` names
/// one, and an empty or unknown name is no template.
fn reference_thing(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    power: &[u8],
) -> Option<usize> {
    for module in 0..list.objects[object].modules.len() {
        let Some(data) = module_data(list, ctx, object, module) else {
            continue;
        };
        let Some(module) = data.special_power_module() else {
            continue;
        };
        if module.special_power.as_deref() != Some(power) {
            continue;
        }
        return match data {
            ModuleData::OclSpecialPower(data) => ctx.things.find_index(&data.reference_thing_name),
            _ => None,
        };
    }
    None
}

/// `ScriptEngine::getSkirmishEnemyPlayer`: the script's current player's
/// `Player::getCurrentEnemy`. A skirmish AI asks `getAiEnemy`, which looks
/// again every five seconds and may replace a stale, crippled or absent
/// enemy; the base AI's `getAiEnemy` and a player without one return none.
/// With no enemy, the first human; without a script engine, the action's
/// own player stands in for the current one.
fn action_enemy_player(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    action_player: usize,
) -> Option<usize> {
    let player = list
        .scripts
        .as_ref()
        .and_then(|engine| engine.current_player)
        .filter(|&player| player < ctx.players.players.len())
        .unwrap_or(action_player);
    let enemy = match ctx.players.players[player].ai.as_ref().map(|ai| ai.kind) {
        Some(AiKind::Skirmish) => crate::ai_player::get_ai_enemy(list, ctx, player),
        Some(AiKind::Campaign) | None => None,
    };
    enemy.or_else(|| {
        ctx.players
            .players
            .iter()
            .position(|p| p.player_type == PlayerType::Human)
    })
}

/// `ScriptActions::doSkirmishFireSpecialPowerAtMostCost`: for the first
/// ready module of the power on the player's teams, in retail's prototype,
/// instance and member order, fire it at the most valuable enemy position.
/// A missing player, enemy, power or ready module does nothing.
pub fn fire_special_power_at_most_cost(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    power: &[u8],
) -> io::Result<()> {
    if player >= ctx.players.players.len() {
        return Ok(());
    }
    let Some(enemy) = action_enemy_player(list, ctx, player) else {
        return Ok(());
    };
    if enemy >= ctx.players.players.len() {
        return Ok(());
    }
    let Some(template) = ctx.special_powers.find(power).cloned() else {
        return Ok(());
    };
    let mut radius = 50.0f32;
    if template.radius_cursor_radius > radius {
        radius = template.radius_cursor_radius;
    }
    let prototypes = ctx.players.players[player].team_prototypes.clone();
    for prototype in prototypes {
        let instances = ctx.teams.prototypes[prototype].instances.clone();
        for team in instances {
            let members = ctx.teams.teams[team].members.clone();
            for member in members {
                if !module_is_ready(list, ctx, member, &template)? {
                    continue;
                }
                let Some(mut location) =
                    compute_superweapon_target(list, ctx, player, &template, enemy, radius)?
                else {
                    break;
                };
                let mut location_found = true;
                if is_special_power(&template, "SPECIAL_SNEAK_ATTACK") {
                    if let Some(reference) = reference_thing(list, ctx, member, power) {
                        location_found =
                            crate::build_assistant::calc_closest_construction_zone_location(
                                list,
                                ctx,
                                player,
                                reference,
                                &mut location,
                            )?;
                    }
                }
                if location_found
                    && location[0] * location[0]
                        + location[1] * location[1]
                        + location[2] * location[2]
                        > 0.0
                {
                    do_special_power_at_location(list, ctx, member, power, location)?;
                }
                break;
            }
        }
    }
    Ok(())
}

/// `Object::doSpecialPowerAtObject`, with `SpecialPowerModule`'s: nothing
/// while disabled; while paused its ability is not told and its power is not
/// triggered, though an extending module's own action still runs. Its ability
/// is told, and a power that does not wait for its ability is triggered at
/// the target. `SpecialAbility`, `CashHackSpecialPower`,
/// `DefectorSpecialPower`, `OCLSpecialPower` and `BaikonurLaunchPower` are
/// ported, and a battle plan reads the button's options.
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
    // `Object::doCommandButtonAtObject` and the named script action both
    // add `COMMAND_FIRED_BY_SCRIPT`.
    do_special_power_on(
        list,
        ctx,
        object,
        power,
        Some(target),
        options | crate::particle_uplink::COMMAND_FIRED_BY_SCRIPT,
    )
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
            // `recordBattlePlanSelected()`.
            let player = controlling_player(list, ctx, object);
            if let Some(stats) = crate::academy::stats(ctx, player) {
                stats.chose_a_strategy_for_center = true;
            }
        }
        // `initiateIntentToDoSpecialPower`'s `recordSpecialPowerUsed`,
        // after the walk.
        let classification = ctx
            .special_powers
            .find(power)
            .map_or(0, |t| t.academy_classification);
        let player = controlling_player(list, ctx, object);
        if let Some(stats) = crate::academy::stats(ctx, player) {
            stats.record_special_power_used(classification);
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
    // `SpecialPowerModule::doSpecialPower` and its at-object form tell
    // their update modules of the intent before they trigger; both pass a
    // null `targetPos`, the at-object form's object being a separate
    // argument the spectre update does not read.
    if !power_is_paused(list, object, power) {
        initiate_intent_to_do_special_power(list, ctx, object, power, None, options)?;
    }
    if let Some((uplink, uplink_data)) = find_uplink_module(list, ctx, object, power) {
        // `SpecialPowerModule::doSpecialPower` returns while its timer is
        // paused, before it tells the update modules.
        if power_is_paused(list, object, power) {
            return Ok(());
        }
        let target_pos = target.map(|target| list.objects[target].position);
        if crate::particle_uplink::initiate_intent(
            list,
            ctx,
            object,
            uplink,
            uplink_data,
            target,
            target_pos,
            None,
            options,
        )? {
            // The base's location-less form triggers with no location; its
            // at-object form at the target's position.
            if !module.update_module_starts_attack {
                mark_triggered_at(list, ctx, object, power, target_pos)?;
            }
            return Ok(());
        }
    }
    let launch = match data {
        ModuleData::SpecialPower(_)
        | ModuleData::CashHackSpecialPower(_)
        | ModuleData::DefectorSpecialPower(_)
        | ModuleData::SpyVisionSpecialPower(_)
        | ModuleData::CashBountyPower(_)
        | ModuleData::CleanupAreaPower(_)
        | ModuleData::FireWeaponPower(_) => false,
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
        // The at-object form inherits the base and makes no detonation;
        // only the location-less form then opens the launch door.
        ModuleData::BaikonurLaunchPower(_) => target.is_none(),
        _ => unreachable!("a special power module"),
    };
    // `SpecialPowerModule::doSpecialPowerAtObject` triggers at the
    // object's position; the location-less `doSpecialPower` passes none.
    let location = target.map(|target| list.objects[target].position);
    base_do_special_power(list, ctx, object, timer, power, module, target, location)?;
    // `SpyVisionSpecialPower::doSpecialPower` extends the base with
    // `SpyVisionUpdate::activateSpyVision`; only the location-less form
    // overrides the base, so the object form makes no activation.
    if let (ModuleData::SpyVisionSpecialPower(d), None) = (data, target) {
        activate_spy_vision_power(list, ctx, object, d);
    }
    if let ModuleData::FireWeaponPower(d) = data {
        // `FireWeaponPower` reloads and attacks after the base action; its
        // location-less form attacks the source's own position (the
        // community tree's null-position fix).
        fire_weapon_power_action(
            list,
            ctx,
            object,
            target,
            target.or(Some(object)).map(|o| list.objects[o].position),
            d.max_shots_to_fire,
        )?;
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

/// `SpyVisionSpecialPower::doSpecialPower`'s extension after the base
/// action: the duration grows by every captured unit, capped at
/// `MaxDuration` only while the source has a container, and the first
/// `SpyVisionUpdate` is activated. A source without the update module
/// returns without doing anything, as the original's null check does.
fn activate_spy_vision_power(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    d: &iron_dunes_data::module::SpyVisionSpecialPowerModuleData,
) {
    let mut duration = d.base_duration;
    let contained = crate::ai::group::rider_list(list, ctx, object);
    duration =
        duration.wrapping_add((contained.len() as u32).wrapping_mul(d.bonus_duration_per_captured));
    if duration > d.max_duration {
        duration = d.max_duration;
    }
    let found = (0..list.objects[object].modules.len()).find_map(|module| {
        match module_data(list, ctx, object, module) {
            Some(ModuleData::SpyVisionUpdate(update)) => Some((module, update.clone())),
            _ => None,
        }
    });
    let Some((module, update)) = found else {
        return;
    };
    crate::module::spy_vision::activate(list, ctx, object, module, &update, duration);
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
pub(crate) fn mark_triggered_at(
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
    // `aboutToDoSpecialPower`'s EVA lines, which the client raises.
    list.fx_events
        .push(crate::fx_events::FxEvent::SuperweaponLaunched {
            power_type: template.power_type,
            player,
            team: list.objects[object].team,
        });
    // Then its sounds:
    // the template's `InitiateSound` following the object, and with a
    // location its `InitiateAtLocationSound` there, for the controlling
    // player.
    let audible = |event: &[u8]| !event.is_empty() && !event.eq_ignore_ascii_case(b"NoSound");
    if audible(&template.initiate_sound) {
        list.fx_events.push(crate::fx_events::FxEvent::Sound {
            event: template.initiate_sound.clone(),
            object: Some(id),
            position: None,
            player: None,
        });
    }
    if let Some(location) = location {
        if audible(&template.initiate_at_location_sound) {
            list.fx_events.push(crate::fx_events::FxEvent::Sound {
                event: template.initiate_at_location_sound.clone(),
                object: None,
                position: Some(location),
                player: Some(player),
            });
        }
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
    // `recordGeneralsPointsSpent( cost )`.
    if let Some(stats) = crate::academy::stats(ctx, player) {
        stats.generals_points_spent = stats.generals_points_spent.wrapping_add(cost as u32);
    }
    Ok(true)
}

pub(crate) use crate::particle_uplink::{on_object_created, update as update_uplink};
/// `PUCStatus`, `ParticleUplinkCannonUpdate`'s state and its lifecycle.
/// `on_object_created` is called by `new_object`, and `update_uplink` by
/// `frame::update_module`, under the names they had before the logic moved
/// to `particle_uplink`.
pub use crate::particle_uplink::{set_overridable_destination, LaserStatus, Uplink, UplinkStatus};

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

/// `switchToState`: the door's `DOOR_1_*` model conditions are cleared and
/// set (they pick the launch bone `NeutronMissileUpdate::doLaunch` finds);
/// its FX and idle sound reach the client through [`door_feedback`] (the
/// animation length is the client's). It reports whether the door changed.
/// An opening
/// door times out a frame before the power is ready, and a closing door
/// within half the time to it. Waiting to close follows
/// `initiate_intent_to_do_special_power`, and closing follows that wait.
fn switch_door(
    state: &mut MissileLauncherState,
    conditions: &mut u128,
    dst: DoorState,
    data: &MissileLauncherBuildingUpdateModuleData,
    ready_frame: u32,
    now: u32,
) -> bool {
    if state.door_state == dst {
        return false;
    }
    let door = |name| crate::art::condition_bit(name);
    let all = door("DOOR_1_WAITING_TO_CLOSE")
        | door("DOOR_1_CLOSING")
        | door("DOOR_1_OPENING")
        | door("DOOR_1_WAITING_OPEN");
    // Each state clears the other three and sets its own; closed sets none.
    let set = match dst {
        DoorState::Closed => 0,
        DoorState::Opening => door("DOOR_1_OPENING"),
        DoorState::Open => door("DOOR_1_WAITING_OPEN"),
        DoorState::WaitingToClose => door("DOOR_1_WAITING_TO_CLOSE"),
        DoorState::Closing => door("DOOR_1_CLOSING"),
    };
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
    *conditions = (*conditions & !all) | set;
    true
}

/// `switchToState`'s client side for a door that changed to `dst`: the
/// state's FX at the building, and the open idle sound started as the door
/// opens fully (unless it plays) and stopped in every other state.
fn door_feedback(
    list: &mut ObjectList,
    object: usize,
    data: &MissileLauncherBuildingUpdateModuleData,
    dst: DoorState,
) {
    use crate::fx_events::{FxCause, FxEvent, HeldSound};
    let fx = match dst {
        DoorState::Closed => data.closed_fx,
        DoorState::Opening => data.opening_fx,
        DoorState::Open => data.open_fx,
        DoorState::WaitingToClose => data.waiting_to_close_fx,
        DoorState::Closing => data.closing_fx,
    };
    let position = list.objects[object].position;
    crate::fx_events::record_fx_pos(list, fx, FxCause::MissileLauncherDoor, position, 0.0, 0);
    let id = list.objects[object].id;
    let slot = HeldSound::MissileLauncherOpenIdle;
    if dst == DoorState::Open {
        if !data.open_idle_audio.is_empty() {
            list.fx_events.push(FxEvent::HeldSoundStart {
                holder: id,
                slot,
                event: data.open_idle_audio.clone(),
                object: id,
                unless_playing: true,
            });
        }
    } else {
        list.fx_events
            .push(FxEvent::HeldSoundStop { holder: id, slot });
    }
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
    let mut conditions = o.module_conditions;
    let mut changes = Vec::new();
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
            if switch_door(&mut state, &mut conditions, dst, data, ready_frame, now) {
                changes.push(dst);
            }
        }
        if state.door_state != DoorState::Open && timer.is_ready(power, Some(&mut *player), now)? {
            if switch_door(
                &mut state,
                &mut conditions,
                DoorState::Open,
                data,
                ready_frame,
                now,
            ) {
                changes.push(DoorState::Open);
            }
        } else if state.door_state == DoorState::Closed
            && now >= when_to_start_opening
            && switch_door(
                &mut state,
                &mut conditions,
                DoorState::Opening,
                data,
                ready_frame,
                now,
            )
        {
            changes.push(DoorState::Opening);
        }
    }
    for dst in changes {
        door_feedback(list, object, data, dst);
    }
    let o = &mut list.objects[object];
    o.module_conditions = conditions;
    let ModuleState::MissileLauncher(s) = &mut o.modules[module].state else {
        unreachable!("a MissileLauncherBuildingUpdate");
    };
    *s = state;
    Ok(UPDATE_SLEEP_NONE)
}
