// Based on EA's AcademyStats.cpp and .h; see reference/ea-AcademyStats.cpp.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A player's `AcademyStats`: what it did and did not do in a game, from
//! which a skirmish's score screen picks one tip for its "tactical
//! analysis" list (`ScoreScreen.wnd:ListboxWarschoolAdvice`). Nothing in
//! the logic reads it and `AcademyStats::crc` is empty
//! (`reference/ea-AcademyStats.cpp:1111-1114`), so keeping it changes no
//! logic state. `Player::xfer` does not save it, and a load resets it, as
//! retail's load starts a new game (`player_xfer`).
//!
//! The original's quirks are kept, as they decide which tips can come up:
//! - `init`'s `findDozerCommandSet` writes a copy of its argument, so no
//!   command set is ever found: the supply center's cost is always 1000.
//! - `update` runs while `m_nextUpdateFrame >= now`, which is every frame.
//! - `recordIncome` and tip 30 subtract the wrong way round
//!   (`m_lastIncomeFrame - now`, unsigned), so a player with any income
//!   always has the "no income" tip available.
//! - `recordGuardAbilityUsed` sits after a `return` in
//!   `AIGuardState::onEnter` and nothing records a recovered vehicle, so
//!   tips 21 and 32 are never ruled out.

use iron_dunes_data::thing::ThingTemplate;

use crate::game_logic::is_kind_of;
use crate::object::{NewObjectContext, ObjectList};
use iron_dunes_data::module::ModuleData;

/// `MAX_ADVICE_TIPS`.
pub const MAX_ADVICE_TIPS: u32 = 1;
/// `LOGICFRAMES_PER_SECOND`.
const FPS: u32 = 30;
/// `ACT_UPGRADE_RADAR` and `ACT_SUPERPOWER`
/// (`TheAcademyClassificationTypeNames`).
pub const ACT_UPGRADE_RADAR: usize = 1;
pub const ACT_SUPERPOWER: usize = 2;

/// The counters `AcademyStats::init` resets, by the original's tip
/// numbers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AcademyStats {
    pub first_update: bool,
    /// The side is none of USA, China and GLA: no advice at all.
    pub unknown_side: bool,
    /// The side is GLA (tip 20) or China (tip 35).
    pub gla: bool,
    pub china: bool,
    // 2, 22
    pub spent_cash_before_building_supply_center: bool,
    pub supply_centers_built: u32,
    pub supply_center_cost: u32,
    // 3
    pub researched_radar: bool,
    // 4
    pub peons_built: u32,
    // 5
    pub structures_captured: u32,
    // 6
    pub generals_points_spent: u32,
    // 7
    pub special_powers_used: u32,
    // 8
    pub structures_garrisoned: u32,
    // 9
    pub idle_building_units_max_frames: u32,
    pub last_unit_built_frame: u32,
    // 10
    pub drag_select_units: u32,
    // 11
    pub upgrades_purchased: u32,
    // 12
    pub power_out_max_frames: u32,
    pub oldest_power_out_frame: u32,
    pub had_power_last_check: bool,
    // 13
    pub gatherers_built: u32,
    // 14
    pub heroes_built: u32,
    // 15
    pub had_a_strategy_center: bool,
    pub chose_a_strategy_for_center: bool,
    // 16
    pub units_entered_tunnel_network: u32,
    pub had_a_tunnel_network: bool,
    // 17
    pub control_groups_used: u32,
    // 18
    pub secondary_income_units_built: u32,
    // 19
    pub cleared_garrisoned_buildings: u32,
    // 20
    pub salvage_collected: u32,
    // 21
    pub guard_ability_used_count: u32,
    // 26
    pub double_click_attack_move_orders_given: u32,
    // 27, 28, 29
    pub built_barracks_within_five_minutes: bool,
    pub built_war_factory_within_ten_minutes: bool,
    pub built_tech_structure_within_fifteen_minutes: bool,
    // 30
    pub last_income_frame: u32,
    pub max_frames_between_income: u32,
    // 31 (mines: the neutral player's)
    pub mines: u32,
    pub mines_cleared: u32,
    // 32 (sniped: the neutral player's)
    pub vehicles_recovered: u32,
    pub vehicles_sniped: u32,
    // 33
    pub disguisable_vehicles_built: u32,
    pub vehicles_disguised: u32,
    // 35
    pub firestorms_created: u32,
}

/// What the tips need from outside the player's own stats.
#[derive(Debug, Clone, Copy, Default)]
pub struct AdviceContext {
    /// `TheGameLogic->getFrame()`.
    pub now: u32,
    /// `TheGlobalData->m_useAlternateMouse`.
    pub alternate_mouse: bool,
    /// The local player's `getMines()`: tip 31 reads the local player's
    /// count, which only the neutral player's ever raises.
    pub local_mines: u32,
    /// The neutral player's `getVehiclesSniped()`.
    pub neutral_vehicles_sniped: u32,
}

impl AcademyStats {
    /// `AcademyStats::init` for a player whose template's base side is
    /// `base_side` (empty for none).
    pub fn new(base_side: &[u8]) -> AcademyStats {
        let is = |s: &str| base_side.eq_ignore_ascii_case(s.as_bytes());
        AcademyStats {
            first_update: true,
            unknown_side: !(is("USA") || is("China") || is("GLA")),
            gla: is("GLA"),
            china: is("China"),
            // No dozer command set is ever found (see the module notes).
            supply_center_cost: 1000,
            ..AcademyStats::default()
        }
    }

    /// `AcademyStats::update`'s polled checks, every frame. `money` and
    /// `has_power` are the player's now. The first update also records
    /// each object the player starts with, which the caller does with
    /// [`AcademyStats::record_production`] before calling this.
    pub fn update(&mut self, now: u32, money: u32, has_power: bool) {
        if self.unknown_side {
            return;
        }
        // 2) Did player run out of money before building a supply center?
        if self.supply_centers_built == 0
            && !self.spent_cash_before_building_supply_center
            && money < self.supply_center_cost
        {
            self.spent_cash_before_building_supply_center = true;
        }
        // 12) Was player out of power for more than 10 minutes?
        if has_power != self.had_power_last_check {
            if !has_power {
                self.oldest_power_out_frame = now;
            } else {
                let frames = now.wrapping_sub(self.oldest_power_out_frame);
                if frames > self.power_out_max_frames {
                    self.power_out_max_frames = frames;
                }
            }
            self.had_power_last_check = has_power;
        }
        self.first_update = false;
    }

    /// `AcademyStats::recordProduction`.
    pub fn record_production(&mut self, t: &ThingTemplate, tunnel: bool, now: u32) {
        let k = |name: &str| is_kind_of(t, name);
        if k("FS_SUPPLY_CENTER") {
            self.supply_centers_built += 1;
        }
        if k("DOZER") {
            self.peons_built += 1;
        }
        if (k("INFANTRY") || k("VEHICLE")) && !k("DOZER") && !k("HARVESTER") {
            let idle = now.wrapping_sub(self.last_unit_built_frame);
            if idle > self.idle_building_units_max_frames {
                self.idle_building_units_max_frames = idle;
            }
            self.last_unit_built_frame = now;
        }
        if k("HARVESTER") {
            self.gatherers_built += 1;
        }
        if k("HERO") {
            self.heroes_built += 1;
        }
        if k("FS_STRATEGY_CENTER") {
            self.had_a_strategy_center = true;
        }
        if tunnel {
            self.had_a_tunnel_network = true;
        }
        if k("MONEY_HACKER") || k("FS_BLACK_MARKET") || k("FS_SUPPLY_DROPZONE") {
            self.secondary_income_units_built += 1;
        }
        if k("FS_BARRACKS") && now <= 300 * FPS {
            self.built_barracks_within_five_minutes = true;
        }
        if k("FS_WARFACTORY") && now <= 600 * FPS {
            self.built_war_factory_within_ten_minutes = true;
        }
        if k("FS_ADVANCED_TECH") && now <= 900 * FPS {
            self.built_tech_structure_within_fifteen_minutes = true;
        }
        if k("DISGUISER") {
            self.disguisable_vehicles_built += 1;
        }
    }

    /// `AcademyStats::recordUpgrade` for an upgrade of academy
    /// classification `classification`.
    pub fn record_upgrade(&mut self, classification: usize, granted: bool) {
        if classification == ACT_UPGRADE_RADAR {
            self.researched_radar = true;
        }
        if !granted {
            self.upgrades_purchased += 1;
        }
    }

    /// `AcademyStats::recordSpecialPowerUsed`.
    pub fn record_special_power_used(&mut self, classification: usize) {
        if classification == ACT_SUPERPOWER {
            self.special_powers_used += 1;
        }
    }

    /// `AcademyStats::recordIncome`, with its backwards subtraction.
    pub fn record_income(&mut self, now: u32) {
        let delta = self.last_income_frame.wrapping_sub(now);
        if delta > self.max_frames_between_income {
            self.max_frames_between_income = delta;
        }
        self.last_income_frame = now;
    }

    /// `AcademyStats::calculateAcademyAdvice`: the tips, each `"\n\n"`
    /// and a `ACADEMY:` label, or none. `rand(lo, hi)` is
    /// `GameClientRandomValue`, which the original calls for every
    /// available tip, in both of each tier's passes.
    pub fn calculate_advice(
        &self,
        ctx: &AdviceContext,
        rand: &mut dyn FnMut(i32, i32) -> i32,
    ) -> Option<Vec<&'static str>> {
        if self.unknown_side {
            return None;
        }
        // The tiers update the maxima they read; on a copy, as the
        // original's would only matter to a second call.
        let mut s = self.clone();
        let mut tips: Vec<&'static str> = Vec::new();
        let tier1 = s.tier1(ctx);
        choose(&tier1, &mut tips, rand);
        if (tips.len() as u32) < MAX_ADVICE_TIPS {
            let tier2 = s.tier2();
            choose(&tier2, &mut tips, rand);
            if (tips.len() as u32) < MAX_ADVICE_TIPS {
                let tier3 = s.tier3(ctx);
                choose(&tier3, &mut tips, rand);
            }
        }
        (!tips.is_empty()).then_some(tips)
    }

    /// `evaluateTier1Advice`'s available tips, in order.
    fn tier1(&mut self, ctx: &AdviceContext) -> Vec<&'static str> {
        let mut t = Vec::new();
        if self.spent_cash_before_building_supply_center {
            t.push("ACADEMY:BuildSupplyCenterEarlier");
        }
        if !self.researched_radar {
            t.push("ACADEMY:TryBuildingRadar");
        }
        if self.peons_built < 2 {
            t.push("ACADEMY:BuildMorePeons");
        }
        if self.structures_captured == 0 {
            t.push("ACADEMY:TryCapturingStructures");
        }
        if self.generals_points_spent == 0 {
            t.push("ACADEMY:SpendGeneralsPoints");
        }
        if self.special_powers_used == 0 {
            t.push("ACADEMY:TryUsingSuperweapons");
        }
        if self.structures_garrisoned == 0 {
            t.push("ACADEMY:TryGarrisoningAStructure");
        }
        let idle = ctx.now.wrapping_sub(self.last_unit_built_frame);
        if idle > self.idle_building_units_max_frames {
            self.idle_building_units_max_frames = idle;
        }
        if self.idle_building_units_max_frames > 300 * FPS || self.last_unit_built_frame == 0 {
            t.push("ACADEMY:IdleBuildingUnits");
        }
        if self.drag_select_units == 0 {
            t.push("ACADEMY:TryDragSelectingUnits");
        }
        if self.upgrades_purchased == 0 {
            t.push("ACADEMY:ResearchUpgrades");
        }
        if !self.had_power_last_check {
            let frames = ctx.now.wrapping_sub(self.oldest_power_out_frame);
            if frames > self.power_out_max_frames {
                self.power_out_max_frames = frames;
            }
        }
        if self.power_out_max_frames > 600 * FPS {
            t.push("ACADEMY:RanOutOfPower");
        }
        if self.gatherers_built == 0 {
            t.push("ACADEMY:BuildMoreGatherers");
        }
        if self.heroes_built == 0 {
            t.push("ACADEMY:BuildAHero");
        }
        t
    }

    /// `evaluateTier2Advice`'s available tips, in order.
    fn tier2(&mut self) -> Vec<&'static str> {
        let mut t = Vec::new();
        if self.had_a_strategy_center && !self.chose_a_strategy_for_center {
            t.push("ACADEMY:PickStrategyCenterPlan");
        }
        if self.had_a_tunnel_network && self.units_entered_tunnel_network == 0 {
            t.push("ACADEMY:UseTunnelNetwork");
        }
        if self.control_groups_used == 0 {
            t.push("ACADEMY:UseControlGroups");
        }
        if self.secondary_income_units_built == 0 {
            t.push("ACADEMY:UseSecondaryIncomeMethods");
        }
        if self.cleared_garrisoned_buildings == 0 {
            t.push("ACADEMY:ClearBuildings");
        }
        if self.gla && self.salvage_collected == 0 {
            t.push("ACADEMY:PickUpSalvage");
        }
        if self.guard_ability_used_count == 0 {
            t.push("ACADEMY:UseGuardAbility");
        }
        if self.supply_centers_built < 2 {
            t.push("ACADEMY:MultipleSupplyCenters");
        }
        t
    }

    /// `evaluateTier3Advice`'s available tips, in order (tip 31 reuses
    /// tip 30's label in the original).
    fn tier3(&mut self, ctx: &AdviceContext) -> Vec<&'static str> {
        let mut t = Vec::new();
        if !ctx.alternate_mouse {
            t.push("ACADEMY:AlternateMouseInterface");
        }
        if self.double_click_attack_move_orders_given == 0 {
            t.push("ACADEMY:DoubleClickAttackMoveGuard");
        }
        if !self.built_barracks_within_five_minutes {
            t.push("ACADEMY:BuildBarracksSooner");
        }
        if !self.built_war_factory_within_ten_minutes {
            t.push("ACADEMY:BuildWarFactorySooner");
        }
        if !self.built_tech_structure_within_fifteen_minutes {
            t.push("ACADEMY:BuildTechStructureSooner");
        }
        let delta = self.last_income_frame.wrapping_sub(ctx.now);
        if delta > self.max_frames_between_income {
            self.max_frames_between_income = delta;
        }
        if self.max_frames_between_income > FPS * 120 || self.last_income_frame == 0 {
            t.push("ACADEMY:NoIncome");
        }
        if ctx.local_mines > 0 && self.mines_cleared == 0 {
            t.push("ACADEMY:NoIncome");
        }
        if ctx.neutral_vehicles_sniped > 0 && self.vehicles_recovered == 0 {
            t.push("ACADEMY:UnmannedVehicles");
        }
        if self.disguisable_vehicles_built > 0 && self.vehicles_disguised == 0 {
            t.push("ACADEMY:DisguisedUnits");
        }
        if self.china && self.firestorms_created == 0 {
            t.push("ACADEMY:Firestorm");
        }
        t
    }
}

/// A tier's two passes: the first counts its available tips (drawing a
/// random value for each, with a range of `0..=-2`), the second draws
/// again for each, from a range that shrinks by one a tip, and takes a
/// tip while its draw is below the tips still wanted.
fn choose(
    available: &[&'static str],
    tips: &mut Vec<&'static str>,
    rand: &mut dyn FnMut(i32, i32) -> i32,
) {
    if available.is_empty() {
        return;
    }
    // The counting pass: `numAvailableTips` is -1 and drops by one a tip.
    let mut n: i32 = -1;
    for _ in available {
        rand(0, n - 1);
        n -= 1;
    }
    // The choosing pass.
    let mut n = available.len() as i32;
    for &tip in available {
        let r = rand(0, n - 1);
        let limit = MAX_ADVICE_TIPS as i32 - tips.len() as i32;
        if r < limit {
            tips.push(tip);
        }
        n -= 1;
    }
}

/// `GetGameClientRandomValue(lo, hi)` over a generator's next 32 bits:
/// `hi` for an empty unsigned range, else `next % (hi - lo + 1) + lo`
/// in unsigned arithmetic.
pub fn client_random_value(next: u32, lo: i32, hi: i32) -> i32 {
    let delta = (hi as u32).wrapping_sub(lo as u32).wrapping_add(1);
    if delta == 0 {
        return hi;
    }
    ((next % delta) as i32).wrapping_add(lo)
}

/// `player->getAcademyStats()->recordProduction( obj, ... )`.
pub(crate) fn record_production(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    object: usize,
) {
    let tunnel = matches!(
        crate::contain::contain_module_data(list, ctx, object),
        Some(ModuleData::TunnelContain(_))
    );
    let now = ctx.frame;
    let t = &ctx.things.templates[list.objects[object].template];
    if let Some(p) = ctx.players.players.get_mut(player) {
        p.academy.record_production(t, tunnel, now);
    }
}

/// The player's stats, for a one-line record.
pub(crate) fn stats<'a>(
    ctx: &'a mut NewObjectContext<'_>,
    player: usize,
) -> Option<&'a mut AcademyStats> {
    ctx.players.players.get_mut(player).map(|p| &mut p.academy)
}

/// `Player::update`'s `getAcademyStats()->update()`: the first update
/// records every object the player has (`updateAcademyStats`); later
/// ones only poll its money and power.
pub(crate) fn update_player(list: &ObjectList, ctx: &mut NewObjectContext<'_>, player: usize) {
    let Some(p) = ctx.players.players.get(player) else {
        return;
    };
    if p.academy.unknown_side {
        return;
    }
    if p.academy.first_update {
        let owned: Vec<usize> = (0..list.objects.len())
            .filter(|&o| {
                list.is_live(o) && crate::upgrade::controlling_player(list, ctx, o) == player
            })
            .collect();
        for o in owned {
            record_production(list, ctx, player, o);
        }
    }
    let now = ctx.frame;
    let p = &mut ctx.players.players[player];
    let (money, power) = (p.money, p.has_sufficient_power(now));
    p.academy.update(now, money, power);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_side_gets_no_advice() {
        let s = AcademyStats::new(b"Civilian");
        let ctx = AdviceContext::default();
        assert_eq!(s.calculate_advice(&ctx, &mut |_, hi| hi), None);
    }

    #[test]
    fn one_tier_one_tip_is_chosen_while_any_is_available() {
        let s = AcademyStats::new(b"USA");
        let ctx = AdviceContext {
            now: 9000,
            ..AdviceContext::default()
        };
        // A draw of 0 takes the first tip offered: radar, as nothing ran
        // short of money yet.
        let tips = s.calculate_advice(&ctx, &mut |_, _| 0).unwrap();
        assert_eq!(tips, ["ACADEMY:TryBuildingRadar"]);
        // Draws that always miss until the range is one wide take the last.
        let tips = s
            .calculate_advice(&ctx, &mut |lo, hi| if hi > lo { hi } else { lo })
            .unwrap();
        assert_eq!(tips, ["ACADEMY:BuildAHero"]);
    }

    #[test]
    fn a_perfect_first_tier_moves_to_the_second() {
        let mut s = AcademyStats::new(b"GLA");
        s.researched_radar = true;
        s.peons_built = 2;
        s.structures_captured = 1;
        s.generals_points_spent = 1;
        s.special_powers_used = 1;
        s.structures_garrisoned = 1;
        s.last_unit_built_frame = 100;
        s.drag_select_units = 1;
        s.upgrades_purchased = 1;
        s.had_power_last_check = true;
        s.gatherers_built = 1;
        s.heroes_built = 1;
        let ctx = AdviceContext {
            now: 200,
            ..AdviceContext::default()
        };
        let tips = s.calculate_advice(&ctx, &mut |_, _| 0).unwrap();
        assert_eq!(tips, ["ACADEMY:UseControlGroups"]);
    }

    #[test]
    fn income_and_production_record_as_the_original_does() {
        let mut s = AcademyStats::new(b"China");
        s.record_income(50);
        // `m_lastIncomeFrame - now` wraps: 0 - 50.
        assert_eq!(s.max_frames_between_income, 0u32.wrapping_sub(50));
        assert_eq!(s.last_income_frame, 50);
        s.record_upgrade(ACT_UPGRADE_RADAR, true);
        assert!(s.researched_radar);
        assert_eq!(s.upgrades_purchased, 0);
        s.record_upgrade(0, false);
        assert_eq!(s.upgrades_purchased, 1);
        s.record_special_power_used(0);
        assert_eq!(s.special_powers_used, 0);
        s.record_special_power_used(ACT_SUPERPOWER);
        assert_eq!(s.special_powers_used, 1);
        // Power: lost at 100, back at 20000.
        s.update(30, 5000, true);
        s.update(100, 5000, false);
        s.update(20000, 5000, true);
        assert_eq!(s.power_out_max_frames, 19900);
        // Money under the supply center's 1000 before one is built.
        s.update(20001, 999, true);
        assert!(s.spent_cash_before_building_supply_center);
    }

    #[test]
    fn the_client_random_value_follows_the_original_ranges() {
        assert_eq!(client_random_value(7, 0, 2), 1);
        assert_eq!(client_random_value(7, 0, 0), 0);
        // `0..=-1`: an empty unsigned range gives `hi`.
        assert_eq!(client_random_value(7, 0, -1), -1);
        // `0..=-2`: 2^32 - 1 wide.
        assert_eq!(client_random_value(7, 0, -2), 7);
    }
}
