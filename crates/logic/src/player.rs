// Based on EA's Player.cpp, PlayerList.cpp and Handicap.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Player` and `PlayerList` as `PlayerList::newGame` sets them up from the
//! map's sides, with `TeamFactory::initFromSides` between. Only what a new
//! game sets is kept, with each player's rank and sciences; objects,
//! AI, scores and the user interface are not ported yet.
use crate::ai_player::AiPlayer;
use crate::battle_plan::Plan;
use crate::dict::{ascii, boolean, int, real, unicode};
use crate::object::{NewObjectContext, ObjectId, ObjectList, INVALID_ID, OBJECT_STATUS_DESTROYED};
use crate::team::{TeamFactory, TeamTemplateInfo};
use crate::upgrade::{PlayerUpgrade, UpgradeMask};
use crate::weapon::set_weapon_bonus_condition;
use iron_dunes_core::dict::Dict;
use iron_dunes_core::name_key::{NameKey, NameKeyGenerator, NAMEKEY_INVALID};
use iron_dunes_data::player_template::{PlayerTemplate, PlayerTemplateStore};
use iron_dunes_data::rank::RankStore;
use iron_dunes_data::science::ScienceType;
use iron_dunes_data::thing::{ThingFactory, KIND_OF_NAMES};
use iron_dunes_map::sides::{BuildListInfo, SidesInfo, SidesList};
use iron_dunes_map::terrain_logic::Waypoint;
use std::collections::BTreeMap;
use std::io;

/// `MAX_PLAYER_COUNT`.
pub const MAX_PLAYER_COUNT: usize = 16;
/// `NEUTRAL_PLAYER_COLOR`.
pub const NEUTRAL_PLAYER_COLOR: u32 = 0xffff_ffff;
/// `VictoryConditions.h`'s `VICTORY_NOBUILDINGS` and `VICTORY_NOUNITS`.
pub const VICTORY_NOBUILDINGS: i32 = 1;
pub const VICTORY_NOUNITS: i32 = 2;
/// `GameDifficulty`'s `DIFFICULTY_EASY`, `DIFFICULTY_NORMAL` and
/// `DIFFICULTY_HARD` (`GameCommon.h:141-146`).
pub const DIFFICULTY_EASY: i32 = 0;
pub const DIFFICULTY_NORMAL: i32 = 1;
pub const DIFFICULTY_HARD: i32 = 2;
/// `Handicap::HandicapType` names, as `readFromDict` keys them.
pub const HANDICAP_TYPE_NAMES: [&str; 2] = ["BUILDCOST", "BUILDTIME"];
/// `Handicap::ThingType` names.
pub const HANDICAP_THING_NAMES: [&str; 2] = ["GENERIC", "BUILDINGS"];

/// `Relationship`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relationship {
    Enemies = 0,
    Neutral = 1,
    Allies = 2,
}

/// `PlayerType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerType {
    Human = 0,
    Computer = 1,
}

/// `GameLogic.h`'s game mode, in the original's order. `None` is
/// `GAME_NONE`, which the original keeps last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GameMode {
    SinglePlayer,
    Lan,
    Skirmish,
    Replay,
    Shell,
    Internet,
    #[default]
    None,
}

/// `TunnelTracker`: what a player's tunnels, or a set of joined caves, share.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TunnelTracker {
    /// `m_tunnelIDs`, in the order registered; its count is their number.
    pub tunnel_ids: Vec<u32>,
    /// `m_containList`.
    pub contained: Vec<usize>,
    /// `m_curNemesisID` and `m_nemesisTimestamp`.
    pub cur_nemesis: u32,
    pub nemesis_timestamp: u32,
}

/// The AI a computer player gets: `AIPlayer` or `AISkirmishPlayer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiKind {
    Campaign,
    Skirmish,
}

/// `Handicap`: multipliers by `HandicapType` then `ThingType`.
pub type Handicap = [[f32; 2]; 2];

/// `Handicap::init`.
pub const NEW_HANDICAP: Handicap = [[1.0; 2]; 2];

/// What `SidesList::prepareForMP_or_Skirmish` keeps on the original
/// `SidesList`: the saved sides and teams, and the occupied slot
/// dictionaries. The port has no process-wide `TheSidesList`, so this stays
/// here until [`PlayerList::new_game`] runs `Player::initFromDict`'s
/// skirmish branch after `SidesList::validateSides`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct SkirmishStage {
    pub sides: Vec<SidesInfo>,
    pub teams: Vec<Dict>,
    pub slots: Vec<Dict>,
}

thread_local! {
    /// The prepared skirmish sides, kept per thread until the new game
    /// consumes them.
    static SKIRMISH_STAGE: std::cell::RefCell<Option<SkirmishStage>> =
        const { std::cell::RefCell::new(None) };
}

/// Keep the sides, teams and slots `prepareForMP_or_Skirmish` saved for
/// [`PlayerList::new_game`].
pub(crate) fn stage_skirmish_sides(sides: Vec<SidesInfo>, teams: Vec<Dict>, slots: Vec<Dict>) {
    SKIRMISH_STAGE.with(|stage| {
        *stage.borrow_mut() = Some(SkirmishStage {
            sides,
            teams,
            slots,
        })
    });
}

fn take_skirmish_stage() -> Option<SkirmishStage> {
    SKIRMISH_STAGE.with(|stage| stage.borrow_mut().take())
}

/// What `newGame` reads from outside the player and team lists.
pub struct NewGameContext<'a> {
    pub name_keys: &'a mut NameKeyGenerator,
    pub player_templates: &'a mut PlayerTemplateStore,
    /// `GlobalData::m_defaultStartingCash`.
    pub default_starting_cash: u32,
    /// `TheGameInfo`'s starting cash, None without a game info (a
    /// campaign game).
    pub game_info_starting_cash: Option<u32>,
    /// `AIData`'s `ForceSkirmishAI`.
    pub force_skirmish_ai: bool,
    /// `TheRankInfoStore`.
    pub ranks: &'a RankStore,
    /// Whether `TheNetwork` exists.
    pub network: bool,
    /// `TerrainLogic`'s waypoints, for the teams' homes.
    pub waypoints: &'a [Waypoint],
}

/// `BattlePlanBonuses`: the army bonuses an active strategy-center battle
/// plan grants its player (`reference/ea-BattlePlanUpdate.h:109-122`).
/// `Player::m_battlePlanBonuses` is allocated the first time a plan
/// activates and is never freed while the player exists; removing the last
/// plan only resets the fields, which is why `Player::crc` hashes an
/// allocated, neutral object afterwards.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BattlePlanBonuses {
    pub armor_scalar: f32,
    pub sight_range_scalar: f32,
    pub bombardment: i32,
    pub hold_the_line: i32,
    pub search_and_destroy: i32,
    /// `KindOfMaskType`: bits indexed by [`KIND_OF_NAMES`].
    pub valid_kind_of: u128,
    pub invalid_kind_of: u128,
}

impl Default for BattlePlanBonuses {
    /// `BattlePlanUpdate`'s constructor: no change, with default
    /// (empty) kind masks.
    fn default() -> Self {
        Self {
            armor_scalar: 1.0,
            sight_range_scalar: 1.0,
            bombardment: 0,
            hold_the_line: 0,
            search_and_destroy: 0,
            valid_kind_of: 0,
            invalid_kind_of: 0,
        }
    }
}

/// `ALL_PLANS`: a weapon-bonus flag removal large enough to be negative
/// under any stacking.
const ALL_PLANS: i32 = 1_000_000;

/// `WEAPONBONUSCONDITION_BATTLEPLAN_*`, by their indices in
/// [`iron_dunes_data::weapon::WEAPON_BONUS_NAMES`].
const BATTLEPLAN_BOMBARDMENT: u32 = 1 << 12;
const BATTLEPLAN_HOLDTHELINE: u32 = 1 << 13;
const BATTLEPLAN_SEARCHANDDESTROY: u32 = 1 << 14;

/// `localApplyBattlePlanBonusesToObject` (`reference/ea-Player.cpp:3518-3594`):
/// validate `object` or, for a projectile, its producer; apply the armor
/// and sight scalars only to non-projectiles; then set or clear the three
/// battle-plan weapon conditions on the object itself, in their order,
/// each rescanning the weapon set as retail does. Returns whether the
/// shroud clearing range changed.
fn apply_battle_plan_bonuses_to_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    bonus: &BattlePlanBonuses,
) -> io::Result<bool> {
    let is_projectile = kind_of!(
        &ctx.things.templates[list.objects[object].template],
        "PROJECTILE"
    );
    let validated = if is_projectile {
        let producer = list.objects[object].producer;
        list.find(producer)
    } else {
        Some(object)
    };
    let Some(validated) = validated else {
        return Ok(false);
    };
    let kind_of = ctx.things.templates[list.objects[validated].template].kind_of;
    if kind_of & bonus.valid_kind_of == 0 || kind_of & bonus.invalid_kind_of != 0 {
        return Ok(false);
    }

    let mut relook = false;
    if !is_projectile {
        if bonus.armor_scalar != 1.0 {
            crate::body::apply_damage_scalar(&mut list.objects[object], bonus.armor_scalar);
        }
        if bonus.sight_range_scalar != 1.0 {
            let o = &mut list.objects[object];
            o.vision_range *= bonus.sight_range_scalar;
            o.shroud_clearing_range *= bonus.sight_range_scalar;
            relook = true;
        }
    }
    set_weapon_bonus_condition(
        list,
        ctx,
        object,
        BATTLEPLAN_BOMBARDMENT,
        bonus.bombardment > 0,
    )?;
    set_weapon_bonus_condition(
        list,
        ctx,
        object,
        BATTLEPLAN_HOLDTHELINE,
        bonus.hold_the_line > 0,
    )?;
    set_weapon_bonus_condition(
        list,
        ctx,
        object,
        BATTLEPLAN_SEARCHANDDESTROY,
        bonus.search_and_destroy > 0,
    )?;
    Ok(relook)
}

/// `Player`, the parts a new game sets.
#[derive(Debug, Clone, PartialEq)]
pub struct Player {
    pub index: usize,
    /// An index into the player template store; None for the neutral
    /// player (and a player whose faction is unknown).
    pub template: Option<usize>,
    pub side: Vec<u8>,
    pub base_side: Vec<u8>,
    pub production_cost_changes: BTreeMap<NameKey, f32>,
    pub production_time_changes: BTreeMap<NameKey, f32>,
    pub production_veterancy_levels: BTreeMap<NameKey, usize>,
    pub color: u32,
    pub night_color: u32,
    pub money: u32,
    /// `ScoreKeeper::m_totalMoneyEarned`.
    pub money_earned: i32,
    /// The rest of `m_scoreKeeper`, which the logic never reads.
    pub score_keeper: crate::score_keeper::ScoreKeeper,
    /// `m_academyStats`, which the logic never reads either.
    pub academy: crate::academy::AcademyStats,
    /// `ResourceGatheringManager::m_supplyWarehouses`.
    pub supply_warehouses: Vec<crate::object::ObjectId>,
    /// `ResourceGatheringManager::m_supplyCenters`.
    pub supply_centers: Vec<crate::object::ObjectId>,
    pub handicap: Handicap,
    pub display_name: Vec<u16>,
    /// `m_playerName`: the side's `playerName`, qualified for a skirmish
    /// computer (its teams and default team use the qualified name).
    pub name: Vec<u8>,
    /// `m_playerNameKey`: always the side's unqualified `playerName`.
    pub name_key: NameKey,
    pub player_type: PlayerType,
    pub ai: Option<AiPlayer>,
    pub observer: bool,
    pub is_player_dead: bool,
    pub is_preorder: bool,
    pub mp_start_index: i32,
    /// `m_skillPointsModifier`.
    pub skill_points_modifier: f32,
    /// `m_sciencesDisabled` and `m_sciencesHidden`.
    pub sciences_disabled: Vec<ScienceType>,
    pub sciences_hidden: Vec<ScienceType>,
    /// `m_teamRelations`: overrides toward teams, by index.
    pub team_relations: BTreeMap<usize, Relationship>,
    /// `Player::getCurrentEnemy`, the AI's enemy; none until it picks one.
    pub current_enemy: Option<usize>,
    /// `m_playerRelations`, by player index.
    pub relations: BTreeMap<usize, Relationship>,
    /// `m_attackedBy`, the players who have attacked this one.
    pub attacked_by: std::collections::BTreeSet<usize>,
    /// `m_attackedFrame`.
    pub attacked_frame: u32,
    /// `m_logicalRetaliationModeEnabled` (`Player.h:827`): whether this
    /// player's units answer damage by ordering idle friends to retaliate
    /// (`reference/ea-ActiveBody.cpp:692-720`). Off until the client's
    /// `MSG_ENABLE_RETALIATION_MODE` turns it on.
    pub retaliation_mode_enabled: bool,
    /// Indexes into [`TeamFactory::prototypes`].
    pub team_prototypes: Vec<usize>,
    /// An index into [`TeamFactory::teams`].
    pub default_team: Option<usize>,
    /// `m_unitsShouldHunt`.
    pub units_should_hunt: bool,
    pub build_list: Vec<BuildListInfo>,
    pub can_build_base: bool,
    pub can_build_units: bool,
    pub list_in_score_screen: bool,
    pub rank_level: i32,
    pub skill_points: i32,
    pub level_up: i32,
    /// `m_cashBountyPercent`.
    pub cash_bounty_percent: f32,
    pub level_down: i32,
    pub science_purchase_points: i32,
    /// `m_bombardBattlePlans`, `m_holdTheLineBattlePlans` and
    /// `m_searchAndDestroyBattlePlans`: how many of the player's strategy
    /// centers have each plan active.
    pub bombard_battle_plans: i32,
    pub hold_the_line_battle_plans: i32,
    pub search_and_destroy_battle_plans: i32,
    /// `m_battlePlanBonuses`: `None` until a plan first activates, then
    /// allocated until the player is destroyed.
    pub battle_plan_bonuses: Option<BattlePlanBonuses>,
    /// `m_sciences`, in the order they were gained.
    pub sciences: Vec<ScienceType>,
    /// `m_specialPowerReadyTimerList`: the name of each special power
    /// whose timer the player's objects share, and its ready frame.
    pub special_power_ready_timers: Vec<(Vec<u8>, u32)>,
    /// `m_upgradeList`, newest first, and its masks.
    pub upgrades: Vec<PlayerUpgrade>,
    pub upgrades_in_progress: UpgradeMask,
    pub upgrades_completed: UpgradeMask,
    /// `m_kindOfPercentProductionChangeList`, in the order added.
    pub kind_of_production_cost_changes: Vec<KindOfProductionCostChange>,
    /// `Energy`'s `m_energyProduction` and `m_energyConsumption`.
    pub energy_production: i32,
    pub energy_consumption: i32,
    /// `m_radarDisabled`, while short of power.
    pub radar_disabled: bool,
    pub radar_count: i32,
    pub disable_proof_radar_count: i32,
    /// `Energy::m_powerSabotagedTillFrame`: the frame a saboteur's power
    /// outage ends, or 0 when power has not been sabotaged.
    pub power_sabotaged_till_frame: u32,
    /// `AIPlayer::m_supplySourceAttackCheckFrame`.
    pub supply_source_attack_check_frame: u32,
    /// `AIPlayer::m_attackedSupplyCenter`.
    pub attacked_supply_center: ObjectId,
    /// `m_tunnelSystem`, which only `initFromDict` makes.
    pub tunnel_system: Option<TunnelTracker>,
}

/// `KindOfPercentProductionChange`: a cost change for objects of any of
/// the kinds, counted once for each upgrade that added it.
#[derive(Debug, Clone, PartialEq)]
pub struct KindOfProductionCostChange {
    pub kind_of: u128,
    pub percent: f32,
    pub ref_count: u32,
}

/// The mask bit of a `KindOf` name, as `MAKE_KINDOF_MASK` makes it.
fn kind_of_mask(name: &str) -> u128 {
    1 << KIND_OF_NAMES
        .iter()
        .position(|&kind| kind == name)
        .expect("a KindOf name")
}

/// `ThingTemplate::isBuildFacility`, calculated once in
/// `ThingTemplate::resolveNames`: what a prerequisite names, and command
/// centers.
fn build_facility_templates(things: &ThingFactory) -> Vec<bool> {
    let mut facilities = vec![false; things.templates.len()];
    for (index, thing) in things.templates.iter().enumerate() {
        if kind_of!(thing, "COMMANDCENTER") {
            facilities[index] = true;
        }
        for prerequisite in &thing.prerequisites {
            for unit in &prerequisite.units {
                if let Some(facility) = things.find_index(unit) {
                    facilities[facility] = true;
                }
            }
        }
    }
    facilities
}

impl Player {
    /// The constructor, before its `init(NULL)`.
    fn new(index: usize) -> Self {
        Self {
            index,
            template: None,
            side: Vec::new(),
            base_side: Vec::new(),
            production_cost_changes: BTreeMap::new(),
            production_time_changes: BTreeMap::new(),
            production_veterancy_levels: BTreeMap::new(),
            color: 0,
            night_color: 0,
            money: 0,
            money_earned: 0,
            score_keeper: crate::score_keeper::ScoreKeeper::new(0),
            academy: crate::academy::AcademyStats::default(),
            supply_warehouses: Vec::new(),
            supply_centers: Vec::new(),
            handicap: NEW_HANDICAP,
            display_name: Vec::new(),
            name: Vec::new(),
            name_key: NAMEKEY_INVALID,
            player_type: PlayerType::Computer,
            ai: None,
            observer: false,
            is_player_dead: false,
            is_preorder: false,
            mp_start_index: 0,
            skill_points_modifier: 1.0,
            sciences_disabled: Vec::new(),
            sciences_hidden: Vec::new(),
            team_relations: BTreeMap::new(),
            current_enemy: None,
            relations: BTreeMap::new(),
            attacked_by: std::collections::BTreeSet::new(),
            attacked_frame: 0,
            retaliation_mode_enabled: false,
            team_prototypes: Vec::new(),
            default_team: None,
            units_should_hunt: false,
            build_list: Vec::new(),
            can_build_base: true,
            can_build_units: true,
            list_in_score_screen: true,
            rank_level: 0,
            skill_points: 0,
            level_up: 0,
            cash_bounty_percent: 0.0,
            level_down: 0,
            science_purchase_points: 0,
            bombard_battle_plans: 0,
            hold_the_line_battle_plans: 0,
            search_and_destroy_battle_plans: 0,
            battle_plan_bonuses: None,
            sciences: Vec::new(),
            special_power_ready_timers: Vec::new(),
            upgrades: Vec::new(),
            upgrades_in_progress: 0,
            upgrades_completed: 0,
            kind_of_production_cost_changes: Vec::new(),
            energy_production: 0,
            energy_consumption: 0,
            radar_disabled: false,
            radar_count: 0,
            disable_proof_radar_count: 0,
            power_sabotaged_till_frame: 0,
            supply_source_attack_check_frame: 0,
            attacked_supply_center: INVALID_ID,
            tunnel_system: None,
        }
    }

    /// `addKindOfProductionCostChange`: an equal change is counted again.
    pub fn add_kind_of_production_cost_change(&mut self, kind_of: u128, percent: f32) {
        let changes = &mut self.kind_of_production_cost_changes;
        match changes
            .iter_mut()
            .find(|c| c.percent == percent && c.kind_of == kind_of)
        {
            Some(change) => change.ref_count += 1,
            None => changes.push(KindOfProductionCostChange {
                kind_of,
                percent,
                ref_count: 1,
            }),
        }
    }

    /// `removeKindOfProductionCostChange`.
    pub fn remove_kind_of_production_cost_change(&mut self, kind_of: u128, percent: f32) {
        let changes = &mut self.kind_of_production_cost_changes;
        if let Some(at) = changes
            .iter()
            .position(|c| c.percent == percent && c.kind_of == kind_of)
        {
            changes[at].ref_count -= 1;
            if changes[at].ref_count == 0 {
                changes.remove(at);
            }
        }
    }

    /// `getNumBattlePlansActive`.
    pub fn num_battle_plans_active(&self) -> i32 {
        self.bombard_battle_plans
            + self.hold_the_line_battle_plans
            + self.search_and_destroy_battle_plans
    }

    /// The player's objects in `Player::iterateObjects` order:
    /// `m_playerTeamPrototypes` order, each prototype's instances newest
    /// first, each team's `m_objects` newest first.
    pub(crate) fn objects_in_iteration_order(&self, teams: &TeamFactory) -> Vec<usize> {
        self.team_members(teams).collect()
    }

    /// `Player::applyBattlePlanBonusesForPlayerObjects`'s accumulation
    /// half, without the object walk.
    fn accumulate_battle_plan_bonuses(&mut self, bonus: &BattlePlanBonuses) {
        if let Some(existing) = self.battle_plan_bonuses.as_mut() {
            existing.armor_scalar *= bonus.armor_scalar;
            existing.sight_range_scalar *= bonus.sight_range_scalar;
            existing.bombardment = (existing.bombardment + bonus.bombardment).max(0);
            existing.hold_the_line = (existing.hold_the_line + bonus.hold_the_line).max(0);
            existing.search_and_destroy =
                (existing.search_and_destroy + bonus.search_and_destroy).max(0);
        } else {
            self.battle_plan_bonuses = Some(*bonus);
        }
    }

    /// `addRadar`; whether the player just got radar, for the "radar
    /// online" sound ([`radar_edge_sound`]).
    pub fn add_radar(&mut self, disable_proof: bool) -> bool {
        let had = self.has_radar();
        self.radar_count += 1;
        if disable_proof {
            self.disable_proof_radar_count += 1;
        }
        !had && self.has_radar()
    }

    /// `removeRadar`; whether the player just lost radar, for the "radar
    /// offline" sound ([`radar_edge_sound`]).
    pub fn remove_radar(&mut self, disable_proof: bool) -> bool {
        let had = self.has_radar();
        self.radar_count -= 1;
        if disable_proof {
            self.disable_proof_radar_count -= 1;
        }
        had && !self.has_radar()
    }

    /// `Player::update`'s power-sabotage expiry check: a sabotage frame in
    /// the future stays until the frame after it, then power returns to
    /// what the current production and consumption say.
    pub fn update(
        list: &mut ObjectList,
        ctx: &mut NewObjectContext<'_>,
        player: usize,
    ) -> io::Result<()> {
        let p = &ctx.players.players[player];
        if p.power_sabotaged_till_frame == 0 || ctx.frame <= p.power_sabotaged_till_frame {
            return Ok(());
        }
        ctx.players.players[player].set_power_sabotaged_till_frame(0);
        let brown_out = !ctx.players.players[player].has_sufficient_power(ctx.frame);
        Player::on_power_brown_out_change(list, ctx, player, brown_out);
        Ok(())
    }

    /// `AIPlayer::isSupplySourceAttacked`: at most once every ten frames,
    /// when the player was attacked in the last ten, look for a supply
    /// source whose active body was damaged in the last ten frames.
    pub fn is_supply_source_attacked(
        &mut self,
        list: &ObjectList,
        teams: &TeamFactory,
        things: &ThingFactory,
        frame: u32,
    ) -> bool {
        if self.ai.is_none() {
            return false;
        }
        const SCAN_RATE: u32 = 10;
        if frame == 0 {
            self.supply_source_attack_check_frame = frame.wrapping_add(SCAN_RATE);
            return false;
        }
        self.attacked_supply_center = INVALID_ID;
        if frame < self.supply_source_attack_check_frame {
            return false;
        }
        if self.attacked_frame.wrapping_add(SCAN_RATE) < frame {
            return false;
        }
        self.supply_source_attack_check_frame = frame.wrapping_add(SCAN_RATE);

        let found = self.team_members(teams).find_map(|member| {
            let object = &list.objects[member];
            let thing = &things.templates[object.template];
            if !kind_of!(thing, "CASH_GENERATOR")
                && !kind_of!(thing, "DOZER")
                && !kind_of!(thing, "HARVESTER")
            {
                return None;
            }
            let body = crate::body::active_body_data(object)?;
            // The original checks the last damage's `m_noEffect`, not
            // `m_lastDamageCleared` (which belongs to
            // `getClearableLastAttacker`). An active body only records
            // damage that took effect, so the timestamp alone decides.
            (body.last_damage_timestamp.wrapping_add(SCAN_RATE) > frame).then_some(object.id)
        });
        match found {
            Some(id) => {
                self.attacked_supply_center = id;
                true
            }
            None => false,
        }
    }

    /// `resetOrStartSpecialPowerReadyFrame`: a timer not yet started is
    /// ready now, and one started is ready after the power's reload time.
    pub(crate) fn reset_or_start_special_power_ready_frame(
        &mut self,
        name: &[u8],
        reload_time: u32,
        now: u32,
    ) {
        match self.special_power_timer(name) {
            Some(timer) => timer.1 = now.wrapping_add(reload_time),
            None => self.special_power_ready_timers.push((name.to_vec(), now)),
        }
    }

    /// `expressSpecialPowerReadyFrame`.
    pub(crate) fn express_special_power_ready_frame(&mut self, name: &[u8], frame: u32) {
        match self.special_power_timer(name) {
            Some(timer) => timer.1 = frame,
            None => self.special_power_ready_timers.push((name.to_vec(), frame)),
        }
    }

    /// The shared ready frame of a power, if its timer started: what
    /// `getOrStartSpecialPowerReadyFrame` reads, for the interface.
    pub fn special_power_ready_frame(&self, name: &[u8]) -> Option<u32> {
        self.special_power_ready_timers
            .iter()
            .find(|(timer, _)| timer == name)
            .map(|t| t.1)
    }

    /// `getOrStartSpecialPowerReadyFrame`: a timer not yet started is
    /// started, ready now.
    pub(crate) fn get_or_start_special_power_ready_frame(&mut self, name: &[u8], now: u32) -> u32 {
        if let Some(timer) = self.special_power_timer(name) {
            return timer.1;
        }
        self.special_power_ready_timers.push((name.to_vec(), now));
        now
    }

    fn special_power_timer(&mut self, name: &[u8]) -> Option<&mut (Vec<u8>, u32)> {
        self.special_power_ready_timers
            .iter_mut()
            .find(|(timer, _)| timer == name)
    }

    /// `isCapableOfPurchasingScience`: a science it lacks, whose
    /// prerequisites it has, that costs something and no more than its
    /// points.
    pub(crate) fn is_capable_of_purchasing_science(
        &self,
        store: &iron_dunes_data::science::ScienceStore,
        science: ScienceType,
    ) -> bool {
        if science == iron_dunes_data::science::SCIENCE_INVALID || self.has_science(science) {
            return false;
        }
        if self.sciences_disabled.contains(&science) || self.sciences_hidden.contains(&science) {
            return false;
        }
        let Some(info) = store.find(science) else {
            return false;
        };
        info.prerequisite_sciences
            .iter()
            .all(|&s| self.has_science(s))
            && info.purchase_point_cost != 0
            && info.purchase_point_cost <= self.science_purchase_points
    }

    /// `hasScience`.
    pub fn has_science(&self, science: ScienceType) -> bool {
        self.sciences.contains(&science)
    }

    /// `resetRank`: rank 1, with the purchase points of the template and
    /// rank 1, then `resetSciences`: the template's intrinsic sciences as
    /// listed, then each science rank 1 grants that is not already known.
    pub(crate) fn reset_rank(&mut self, template: Option<&PlayerTemplate>, ranks: &RankStore) {
        let rank = |level: i32| {
            usize::try_from(level - 1)
                .ok()
                .and_then(|i| ranks.ranks.get(i))
        };
        self.rank_level = 1;
        self.skill_points = 0;
        self.level_up = rank(2).map_or(i32::MAX, |r| r.skill_points_needed);
        self.level_down = 0;
        self.science_purchase_points = template.map_or(0, |t| t.intrinsic_science_purchase_points)
            + rank(1).map_or(0, |r| r.science_purchase_points_granted);
        self.sciences = template.map_or(Vec::new(), |t| t.intrinsic_sciences.clone());
        for level in 1..=self.rank_level {
            for &science in rank(level).map_or(&[][..], |r| &r.sciences_granted) {
                if !self.has_science(science) {
                    self.sciences.push(science);
                }
            }
        }
    }

    /// `init`: from a template, or as the neutral player, which is allied
    /// with itself. Relationships are otherwise kept. A template's money
    /// of 0 becomes the game info's starting cash, or `GameData`'s default
    /// without one.
    fn init(&mut self, template: Option<(usize, &PlayerTemplate)>, ctx: &mut NewGameContext<'_>) {
        self.skill_points_modifier = 1.0;
        self.attacked_frame = 0;
        // deleteUpgradeList.
        self.upgrades.clear();
        self.upgrades_in_progress = 0;
        self.upgrades_completed = 0;
        self.kind_of_production_cost_changes.clear();
        self.radar_count = 0;
        self.disable_proof_radar_count = 0;
        self.radar_disabled = false;
        self.power_sabotaged_till_frame = 0;
        self.supply_source_attack_check_frame = 0;
        self.attacked_supply_center = INVALID_ID;
        self.tunnel_system = None;
        self.is_preorder = false;
        self.is_player_dead = false;
        self.build_list.clear();
        self.default_team = None;
        self.ai = None;
        self.can_build_base = true;
        self.can_build_units = true;
        self.observer = false;
        self.cash_bounty_percent = 0.0;
        self.list_in_score_screen = true;
        self.units_should_hunt = false;
        // m_scoreKeeper.reset.
        self.money_earned = 0;
        self.score_keeper = crate::score_keeper::ScoreKeeper::new(self.index);
        self.supply_warehouses.clear();
        self.supply_centers.clear();
        self.player_type = PlayerType::Computer;
        self.template = template.map(|(index, _)| index);
        match template {
            Some((_, pt)) => {
                self.side = pt.side.clone();
                self.base_side = pt.base_side.clone();
                self.production_cost_changes = pt.production_cost_changes.clone();
                self.production_time_changes = pt.production_time_changes.clone();
                self.production_veterancy_levels = pt.production_veterancy_levels.clone();
                self.color = pt.preferred_color.as_int() | 0xff00_0000;
                self.night_color = self.color;
                self.money = pt.start_money;
                // A template's handicap is never read, so it is new.
                self.handicap = NEW_HANDICAP;
                if self.money == 0 {
                    self.money = ctx
                        .game_info_starting_cash
                        .unwrap_or(ctx.default_starting_cash);
                }
                self.display_name.clear();
                self.name.clear();
                self.name_key = NAMEKEY_INVALID;
                self.observer = pt.observer;
                self.is_player_dead = self.observer;
            }
            None => {
                self.side.clear();
                self.base_side.clear();
                self.production_cost_changes.clear();
                self.production_time_changes.clear();
                self.production_veterancy_levels.clear();
                self.color = NEUTRAL_PLAYER_COLOR;
                self.night_color = NEUTRAL_PLAYER_COLOR;
                self.money = 0;
                self.handicap = NEW_HANDICAP;
                self.display_name.clear();
                self.name.clear();
                self.name_key = ctx.name_keys.name_to_key(b"");
                self.relations.insert(self.index, Relationship::Allies);
            }
        }
        self.reset_rank(template.map(|(_, pt)| pt), ctx.ranks);
        self.sciences_disabled.clear();
        self.sciences_hidden.clear();
        self.special_power_ready_timers.clear();
        // `getAcademyStats()->init( this )`.
        self.academy = crate::academy::AcademyStats::new(&self.base_side);
        // "Always off at the beginning of a game! Only GameLogic::update has
        // the power to turn it on. Don't want to cause desyncs!"
        self.retaliation_mode_enabled = false;
    }

    /// `setLogicalRetaliationModeEnabled` (`Player.h:667`), used by
    /// `MSG_ENABLE_RETALIATION_MODE`.
    pub fn set_retaliation_mode_enabled(&mut self, set: bool) {
        self.retaliation_mode_enabled = set;
    }

    /// `isLogicalRetaliationModeEnabled` (`Player.h:666`).
    pub fn is_retaliation_mode_enabled(&self) -> bool {
        self.retaliation_mode_enabled
    }

    /// `Player::getPlayerDifficulty` (`reference/ea-Player.cpp:1551-1558`):
    /// the AI's own difficulty, or the script engine's global difficulty
    /// (`global`) for a player without one.
    pub fn get_player_difficulty(&self, global: i32) -> i32 {
        self.ai.as_ref().map_or(global, |ai| ai.difficulty)
    }

    /// `setPlayerType`: a computer player gets a skirmish AI when skirmish
    /// or when `ForceSkirmishAI` is set, else a campaign AI.
    pub fn set_player_type(&mut self, player_type: PlayerType, skirmish: bool, force: bool) {
        self.player_type = player_type;
        self.ai = match player_type {
            PlayerType::Human => None,
            PlayerType::Computer if skirmish || force => Some(AiPlayer::new(AiKind::Skirmish)),
            PlayerType::Computer => Some(AiPlayer::new(AiKind::Campaign)),
        };
        // The constructors: a campaign AI's production starts off, a
        // skirmish AI's on.
        if let Some(ai) = &self.ai {
            self.can_build_units = ai.kind == AiKind::Skirmish;
        }
    }

    /// `Player::setUnitsVisionSpied`: every live object of this player whose
    /// template is any of `which_units` changes its spied reference count
    /// for `by_whom`. Being spied is a property of each object, because a
    /// spy may watch only part of the enemy's kind.
    pub(crate) fn set_units_vision_spied(
        list: &mut ObjectList,
        ctx: &NewObjectContext<'_>,
        player: usize,
        setting: bool,
        which_units: u128,
        by_whom: usize,
    ) {
        let slots: Vec<usize> = list.slots().collect();
        for object in slots {
            if !list.is_live(object) {
                continue;
            }
            if crate::upgrade::controlling_player(list, ctx, object) != player {
                continue;
            }
            let template = list.objects[object].template;
            let thing = &ctx.things.templates[template];
            if thing.kind_of & which_units == 0 {
                continue;
            }
            crate::object::set_vision_spied(list, ctx, object, setting, by_whom);
        }
    }

    /// `Player::getRelationship`: a relationship override for `team`, then
    /// one for that team's controlling player, else neutral. A missing team
    /// is neutral, as the original's null team is.
    pub fn get_relationship(&self, teams: &TeamFactory, team: usize) -> Relationship {
        if let Some(&relationship) = self.team_relations.get(&team) {
            return relationship;
        }
        let Some(team) = teams.teams.get(team) else {
            return Relationship::Neutral;
        };
        let Some(prototype) = teams.prototypes.get(team.prototype) else {
            return Relationship::Neutral;
        };
        self.relations
            .get(&prototype.owner)
            .copied()
            .unwrap_or(Relationship::Neutral)
    }

    /// `setPlayerRelationship`.
    pub fn set_player_relationship(&mut self, that: usize, relationship: Relationship) {
        self.relations.insert(that, relationship);
    }

    /// The player's teams' members: prototypes in the player's list order,
    /// each prototype's instances newest first, each team's members newest
    /// first, as `Player::hasAny*` walks them.
    fn team_members<'a>(&'a self, teams: &'a TeamFactory) -> impl Iterator<Item = usize> + 'a {
        self.team_prototypes.iter().flat_map(move |&prototype| {
            teams.prototypes[prototype]
                .instances
                .iter()
                .flat_map(move |&team| teams.teams[team].members.iter().copied())
        })
    }

    /// `Player::hasAnyBuildings`: a living, undestroyed member of kind
    /// `STRUCTURE`.
    pub fn has_any_buildings(
        &self,
        list: &ObjectList,
        teams: &TeamFactory,
        things: &ThingFactory,
    ) -> bool {
        self.team_members(teams).any(|member| {
            let object = &list.objects[member];
            !object.effectively_dead
                && object.status & OBJECT_STATUS_DESTROYED == 0
                && kind_of!(&things.templates[object.template], "STRUCTURE")
        })
    }

    /// `Player::hasAnyBuildings(kindOf)`: `kindOf` also requires
    /// `KINDOF_STRUCTURE`, and every bit of the resulting mask must be set.
    pub fn has_any_buildings_with(
        &self,
        list: &ObjectList,
        teams: &TeamFactory,
        things: &ThingFactory,
        kind_of: u128,
    ) -> bool {
        let required = kind_of | kind_of_mask("STRUCTURE");
        self.team_members(teams).any(|member| {
            let object = &list.objects[member];
            !object.effectively_dead
                && object.status & OBJECT_STATUS_DESTROYED == 0
                && things.templates[object.template].kind_of & required == required
        })
    }

    /// `Player::hasAnyUnits`: a living, undestroyed member that is not a
    /// structure, projectile or mine.
    pub fn has_any_units(
        &self,
        list: &ObjectList,
        teams: &TeamFactory,
        things: &ThingFactory,
    ) -> bool {
        self.team_members(teams).any(|member| {
            let object = &list.objects[member];
            let thing = &things.templates[object.template];
            !object.effectively_dead
                && object.status & OBJECT_STATUS_DESTROYED == 0
                && !kind_of!(thing, "STRUCTURE")
                && !kind_of!(thing, "PROJECTILE")
                && !kind_of!(thing, "MINE")
        })
    }

    /// `Player::hasAnyObjects`: a living, undestroyed member that is not a
    /// projectile, inert or mine.
    pub fn has_any_objects(
        &self,
        list: &ObjectList,
        teams: &TeamFactory,
        things: &ThingFactory,
    ) -> bool {
        self.team_members(teams).any(|member| {
            let object = &list.objects[member];
            let thing = &things.templates[object.template];
            !object.effectively_dead
                && object.status & OBJECT_STATUS_DESTROYED == 0
                && !kind_of!(thing, "PROJECTILE")
                && !kind_of!(thing, "INERT")
                && !kind_of!(thing, "MINE")
        })
    }

    /// `Player::hasAnyBuildFacility`. `Team::hasAnyBuildFacility` does not
    /// skip dead members: only the member's template is asked.
    pub fn has_any_build_facility(
        &self,
        list: &ObjectList,
        teams: &TeamFactory,
        things: &ThingFactory,
    ) -> bool {
        let facilities = build_facility_templates(things);
        self.team_members(teams)
            .any(|member| facilities[list.objects[member].template])
    }

    /// `Player::killPlayer`: every team's containers empty first, the
    /// player is dead so OCLs make nothing useful for it, then every
    /// team's surviving members die, except tech buildings, which join the
    /// neutral player's default team. The client's local-player branches
    /// and the single-player computer-stays-alive exception are not
    /// modelled; the money is withdrawn as the original does after them.
    pub fn kill_player(
        list: &mut ObjectList,
        ctx: &mut NewObjectContext<'_>,
        player: usize,
    ) -> io::Result<()> {
        for prototype in ctx.players.players[player].team_prototypes.clone() {
            for team in ctx.teams.prototypes[prototype].instances.clone() {
                let members = ctx.teams.teams[team].members.clone();
                crate::contain::evacuate_all(list, ctx, &members)?;
            }
        }
        ctx.players.players[player].is_player_dead = true;
        for prototype in ctx.players.players[player].team_prototypes.clone() {
            for team in ctx.teams.prototypes[prototype].instances.clone() {
                kill_team(list, ctx, team)?;
            }
        }
        ctx.players.players[player].money = 0;
        Ok(())
    }
}

/// `Player::changeBattlePlan` (`reference/ea-Player.cpp:3423-3501`): the
/// first center to activate a plan adds its bonus and the last to leave
/// removes it. `bonus` is in-out, as in the original: on removal its
/// scalars are inverted and its positive weapon-bonus flags become `-1`
/// before it is applied. Returns the objects whose shroud clearing range
/// changed, for the partition relook the caller performs.
pub fn change_battle_plan(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    plan: Plan,
    delta: i32,
    bonus: &mut BattlePlanBonuses,
) -> io::Result<Vec<usize>> {
    let (add_bonus, remove_bonus) = {
        let p = &mut ctx.players.players[player];
        let mut add = false;
        let mut remove = false;
        match plan {
            Plan::Bombardment => {
                p.bombard_battle_plans += delta;
                if p.bombard_battle_plans == 1 && delta == 1 {
                    add = true;
                } else if p.bombard_battle_plans == 0 && delta == -1 {
                    remove = true;
                }
            }
            Plan::HoldTheLine => {
                p.hold_the_line_battle_plans += delta;
                if p.hold_the_line_battle_plans == 1 && delta == 1 {
                    add = true;
                } else if p.hold_the_line_battle_plans == 0 && delta == -1 {
                    remove = true;
                }
            }
            Plan::SearchAndDestroy => {
                p.search_and_destroy_battle_plans += delta;
                if p.search_and_destroy_battle_plans == 1 && delta == 1 {
                    add = true;
                } else if p.search_and_destroy_battle_plans == 0 && delta == -1 {
                    remove = true;
                }
            }
        }
        (add, remove)
    };
    if add_bonus {
        apply_battle_plan_bonuses_for_player_objects(list, ctx, player, bonus)
    } else if remove_bonus {
        bonus.armor_scalar = 1.0 / bonus.armor_scalar.max(0.01);
        bonus.sight_range_scalar = 1.0 / bonus.sight_range_scalar.max(0.01);
        if bonus.bombardment > 0 {
            bonus.bombardment = -1;
        }
        if bonus.hold_the_line > 0 {
            bonus.hold_the_line = -1;
        }
        if bonus.search_and_destroy > 0 {
            bonus.search_and_destroy = -1;
        }
        apply_battle_plan_bonuses_for_player_objects(list, ctx, player, bonus)
    } else {
        Ok(Vec::new())
    }
}

/// `Player::applyBattlePlanBonusesForPlayerObjects`
/// (`reference/ea-Player.cpp:3625-3661`): allocate or accumulate the
/// player's bonus object, then walk every object in the player's teams in
/// the original's order. Returns the objects whose shroud clearing range
/// changed.
fn apply_battle_plan_bonuses_for_player_objects(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    bonus: &BattlePlanBonuses,
) -> io::Result<Vec<usize>> {
    ctx.players.players[player].accumulate_battle_plan_bonuses(bonus);
    let objects = ctx.players.players[player].objects_in_iteration_order(ctx.teams);
    let mut relook = Vec::new();
    for object in objects {
        if apply_battle_plan_bonuses_to_object(list, ctx, object, bonus)? {
            relook.push(object);
        }
    }
    Ok(relook)
}

/// `Player::applyBattlePlanBonusesForObject`
/// (`reference/ea-Player.cpp:3597-3602`): the player's current bonus to
/// one new or converted object. Returns whether the shroud clearing range
/// changed.
pub fn apply_battle_plan_bonuses_for_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    object: usize,
) -> io::Result<bool> {
    let bonus = ctx.players.players[player].battle_plan_bonuses;
    match bonus {
        Some(bonus) => apply_battle_plan_bonuses_to_object(list, ctx, object, &bonus),
        None => Ok(false),
    }
}

/// `Player::removeBattlePlanBonusesForObject`
/// (`reference/ea-Player.cpp:3605-3622`): an object leaving the team loses
/// the bonuses, with the scalars inverted and every weapon flag forced off.
/// Returns whether the shroud clearing range changed.
pub fn remove_battle_plan_bonuses_for_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    object: usize,
) -> io::Result<bool> {
    let Some(current) = ctx.players.players[player].battle_plan_bonuses else {
        return Ok(false);
    };
    let mut bonus = current;
    bonus.armor_scalar = 1.0 / bonus.armor_scalar.max(0.01);
    bonus.sight_range_scalar = 1.0 / bonus.sight_range_scalar.max(0.01);
    bonus.bombardment = -ALL_PLANS;
    bonus.search_and_destroy = -ALL_PLANS;
    bonus.hold_the_line = -ALL_PLANS;
    apply_battle_plan_bonuses_to_object(list, ctx, object, &bonus)
}

/// [`Player::has_any_buildings`] for a player index and context.
pub fn has_any_buildings(list: &ObjectList, ctx: &NewObjectContext<'_>, player: usize) -> bool {
    ctx.players.players[player].has_any_buildings(list, ctx.teams, ctx.things)
}

/// [`Player::has_any_buildings_with`] for a player index and context.
pub fn has_any_buildings_with(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    kind_of: u128,
) -> bool {
    ctx.players.players[player].has_any_buildings_with(list, ctx.teams, ctx.things, kind_of)
}

/// [`Player::has_any_units`] for a player index and context.
pub fn has_any_units(list: &ObjectList, ctx: &NewObjectContext<'_>, player: usize) -> bool {
    ctx.players.players[player].has_any_units(list, ctx.teams, ctx.things)
}

/// `Player::okToPlayRadarEdgeSound` and, when it is, the radar's online
/// (`online`) or offline sound for `player` (`setPlayerIndex`), noted
/// for the client. Every caller runs inside the logic's update; the
/// client is never quiet in a game.
pub(crate) fn radar_edge_sound(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    online: bool,
) {
    if ctx.frame == 0
        || ctx.players.players[player].is_player_dead
        || crate::dispatch::economy::has_single_player_been_defeated(list, ctx, player)
    {
        return;
    }
    let field = if online {
        "RadarNotifyOnlineSound"
    } else {
        "RadarNotifyOfflineSound"
    };
    list.fx_events.push(crate::fx_events::FxEvent::MiscSoundAt {
        field,
        position: None,
        player: Some(player),
    });
}

/// [`Player::has_any_objects`] for a player index and context.
pub fn has_any_objects(list: &ObjectList, ctx: &NewObjectContext<'_>, player: usize) -> bool {
    ctx.players.players[player].has_any_objects(list, ctx.teams, ctx.things)
}

/// [`Player::has_any_build_facility`] for a player index and context.
pub fn has_any_build_facility(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
) -> bool {
    ctx.players.players[player].has_any_build_facility(list, ctx.teams, ctx.things)
}

/// [`Player::kill_player`] for a player index and context.
pub fn kill_player(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<()> {
    Player::kill_player(list, ctx, player)
}

/// `Player::addToPriorityBuildList`: a one-time entry at the head of the
/// player's build list, built regardless of the automatic flag and before
/// the ordinary entries. The position and angle are kept exactly. It does
/// not reset the AI's `build_delay`; only
/// `AISkirmishPlayer::buildSpecificAIBuilding` does.
pub fn add_to_priority_build_list(
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    template_name: &[u8],
    position: [f32; 3],
    angle: f32,
) {
    let entry = BuildListInfo {
        template_name: template_name.to_vec(),
        location: position,
        angle,
        num_rebuilds: 1,
        priority_build: true,
        ..BuildListInfo::default()
    };
    ctx.players.players[player].build_list.insert(0, entry);
}

/// The beacon template of the player controlling `team`, if any.
fn beacon_template(ctx: &NewObjectContext<'_>, team: usize) -> Option<usize> {
    let prototype = ctx.teams.teams[team].prototype;
    let owner = ctx.teams.prototypes[prototype].owner;
    let template = ctx.players.players[owner].template?;
    let beacon = &ctx.player_templates.templates[template].beacon_template;
    if beacon.is_empty() {
        return None;
    }
    ctx.things.find_index(beacon)
}

/// `Team::killTeam`: containers empty again, then the surviving members
/// that still belong to the team die; tech buildings go to the neutral
/// player's default team instead. A destroyed member is skipped, and so is
/// an effectively dead one unless it is the controlling player's beacon.
fn kill_team(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: usize) -> io::Result<()> {
    let members = ctx.teams.teams[team].members.clone();
    crate::contain::evacuate_all(list, ctx, &members)?;
    let beacon = beacon_template(ctx, team);
    let objects: Vec<usize> = ctx.teams.teams[team]
        .members
        .iter()
        .copied()
        .filter(|&member| {
            let object = &list.objects[member];
            object.team == team
                && object.status & OBJECT_STATUS_DESTROYED == 0
                && (!object.effectively_dead
                    || beacon.is_some_and(|beacon| {
                        crate::contain::is_equivalent_to(ctx, object.template, beacon)
                    }))
        })
        .collect();
    for object in objects {
        let thing = &ctx.things.templates[list.objects[object].template];
        if kind_of!(thing, "TECH_BUILDING") {
            if let Some(neutral) = ctx.players.players[0].default_team {
                crate::capture::set_team(list, ctx, object, neutral)?;
            }
        } else {
            crate::death::kill(list, ctx, object)?;
        }
    }
    Ok(())
}

/// `PlayerList`: all [`MAX_PLAYER_COUNT`] players, of which the first
/// `player_count` are in use, the neutral player first.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerList {
    pub players: Vec<Player>,
    pub player_count: usize,
    /// The local player's index.
    pub local: usize,
    /// `GameLogic::m_gameMode`.
    pub game_mode: GameMode,
    /// Whether `TheNetwork` exists, for `RecorderClass::isMultiplayer`.
    pub network: bool,
    /// Whether `TheSkirmishGameInfo` exists, for
    /// `RecorderClass::isMultiplayer`. `prepare_skirmish_game_sides` stages
    /// the saved sides that make a new game a skirmish.
    pub skirmish_game_info: bool,
    /// `VictoryConditions::m_localSlotNum`: the local player's slot, -1
    /// when the local player is only an observer. `new_game` sets it from
    /// the side that becomes local.
    pub local_slot_num: i32,
    /// `VictoryConditions`' `m_victoryConditions`: `VICTORY_NOBUILDINGS`
    /// and/or `VICTORY_NOUNITS`; 0 until a new game sets them.
    pub victory_conditions: i32,
    /// `VictoryConditions::m_singleAllianceRemaining`: set once a single
    /// alliance is left, and not checked again.
    pub single_alliance_remaining: bool,
    /// `VictoryConditions::m_endFrame`: the frame the single alliance was
    /// decided on.
    pub end_frame: u32,
    /// `VictoryConditions::m_isDefeated`, by player index.
    pub is_defeated: [bool; MAX_PLAYER_COUNT],
    /// `VictoryConditions::m_localPlayerDefeated`: set once the local slot's
    /// own player is found defeated, and not checked again.
    pub local_player_defeated: bool,
    /// `GameLogic::m_isScoringEnabled`: the score keepers count objects.
    pub scoring_enabled: bool,
    /// `TheScriptEngine->getGlobalDifficulty()` as the players are made:
    /// `GameLogic::prepareNewGame` sets it from `MSG_NEW_GAME` before
    /// `startNewGame` makes them (`GameLogicDispatch.cpp:309-319`), and an
    /// `AIPlayer` starts at it (`ea-AIPlayer.cpp:104`). The script engine's
    /// own copy is what scripts and later reads use.
    pub global_difficulty: i32,
}

impl PlayerList {
    /// The constructor: each player's own `init(NULL)` and then the
    /// list's `init`, which keys the empty name.
    pub fn new(name_keys: &mut NameKeyGenerator) -> Self {
        let mut list = Self {
            players: (0..MAX_PLAYER_COUNT).map(Player::new).collect(),
            player_count: 1,
            local: 0,
            game_mode: GameMode::None,
            network: false,
            skirmish_game_info: false,
            local_slot_num: -1,
            local_player_defeated: false,
            victory_conditions: 0,
            single_alliance_remaining: false,
            end_frame: 0,
            is_defeated: [false; MAX_PLAYER_COUNT],
            scoring_enabled: true,
            global_difficulty: DIFFICULTY_NORMAL,
        };
        let empty = name_keys.name_to_key(b"");
        for player in &mut list.players {
            player.color = NEUTRAL_PLAYER_COLOR;
            player.night_color = NEUTRAL_PLAYER_COLOR;
            player.name_key = empty;
            player.relations.insert(player.index, Relationship::Allies);
        }
        list
    }

    /// `VictoryConditions::setVictoryConditions`.
    pub fn set_victory_conditions(&mut self, victory_conditions: i32) {
        self.victory_conditions = victory_conditions;
    }

    /// `VictoryConditions::update`'s early return: victory is only tracked
    /// in a multiplayer game, and only for a local slot or an observer.
    ///
    /// `RecorderClass::isMultiplayer` is false for `GAME_SINGLE_PLAYER` and
    /// `GAME_SHELL` and true when a network or `TheSkirmishGameInfo` exists
    /// (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/Common/Recorder.cpp:1589`).
    /// The port has no recorder game-info slots to inspect in a replay, so
    /// a replay without a network or skirmish game info is not tracked.
    /// `m_localSlotNum` is [`Self::local_slot_num`]; a local player that is
    /// only an observer passes the gate as `m_isObserver` does.
    pub fn victory_is_tracked(&self) -> bool {
        if matches!(self.game_mode, GameMode::SinglePlayer | GameMode::Shell) {
            return false;
        }
        if !self.network && !self.skirmish_game_info {
            return false;
        }
        self.local_slot_num != -1 || self.players[self.local].observer
    }

    /// `findPlayerWithNameKey`: among the players in use.
    pub fn find_player_with_name_key(&self, key: NameKey) -> Option<usize> {
        (0..self.player_count).find(|&i| self.players[i].name_key == key)
    }

    /// `GameLogic::startNewGame`'s challenge-campaign relationship block,
    /// run after `newMap`. With a `ThePlayer` placeholder, its enemies among
    /// the players in use, found through their default teams, become the
    /// local player's mutual enemies; its allies and neutrals are left
    /// alone. Without one, the local player is allied with itself, neutral
    /// with the neutral and `PlyrCivilian` players, and mutual enemies with
    /// every other player. A local player not in use does nothing.
    ///
    /// (`reference/ea-GameLogic.cpp:2097-2144`,
    /// `reference/ea-PlayerList.cpp:397-438`, `reference/ea-Player.cpp:574-614`)
    pub fn apply_challenge_relationships(
        &mut self,
        teams: &TeamFactory,
        local: usize,
        the_player: Option<usize>,
        civilian_name_key: NameKey,
    ) {
        if local >= self.player_count {
            return;
        }
        let placeholder = the_player.filter(|&player| player < self.player_count);
        if let Some(placeholder) = placeholder {
            let source = &self.players[placeholder];
            let enemies: Vec<usize> = (0..self.player_count)
                .filter(|&player| player != placeholder)
                .filter(|&player| match self.players[player].default_team {
                    Some(team) => source.get_relationship(teams, team) == Relationship::Enemies,
                    None => false,
                })
                .collect();
            for enemy in enemies {
                self.players[enemy].set_player_relationship(local, Relationship::Enemies);
                self.players[local].set_player_relationship(enemy, Relationship::Enemies);
            }
            return;
        }

        let civilian = self.find_player_with_name_key(civilian_name_key);
        for player in 0..self.player_count {
            let relationship = if player == local {
                Relationship::Allies
            } else if player != 0 && Some(player) != civilian {
                Relationship::Enemies
            } else {
                Relationship::Neutral
            };
            self.players[player].set_player_relationship(local, relationship);
            self.players[local].set_player_relationship(player, relationship);
        }
    }

    /// `newGame`, after `TeamFactory::reset` in `GameLogic::startNewGame`:
    /// a player for each named side, the local player, the teams, then
    /// the relationships and default teams.
    ///
    /// When `prepare_skirmish_game_sides` has staged the saved skirmish
    /// sides, each occupied slot's `Player::initFromDict` branch runs here,
    /// after the caller's `validateSides`. Without staged skirmish sides a
    /// marked side is quietly made human, as in the original. Errors are
    /// where the original crashes: more players than fit, or a side whose
    /// player is not found.
    pub fn new_game(
        &mut self,
        teams: &mut TeamFactory,
        sides: &mut SidesList,
        ctx: &mut NewGameContext<'_>,
    ) -> io::Result<()> {
        teams.clear();
        for player in &mut self.players {
            player.team_prototypes.clear();
        }
        self.init(ctx);

        self.network = ctx.network;
        let mut skirmish_stage = take_skirmish_stage();
        self.skirmish_game_info = skirmish_stage.is_some();
        // A staged skirmish start sets the mode for this game even when
        // this `PlayerList` previously played a campaign: retail re-reads
        // `m_gameMode` for every `startNewGame`
        // (`reference/ea-GameLogic.cpp:1175`, `:1200-1206`, `:1313-1316`).
        // A LAN or Internet caller has already set its own mode, which the
        // skirmish preparation keeps.
        if self.skirmish_game_info && !matches!(self.game_mode, GameMode::Lan | GameMode::Internet)
        {
            self.game_mode = GameMode::Skirmish;
        }
        let mut set_local = false;
        let mut side = 0;
        while side < sides.sides.len() {
            let player_name_key = ctx.name_keys.name_to_key(b"playerName");
            let name = ascii(&sides.sides[side].dict, player_name_key).unwrap_or_default();
            if name.is_empty() {
                side += 1;
                continue;
            }
            if self.player_count == MAX_PLAYER_COUNT {
                return Err(invalid("more players than fit"));
            }

            // `Player::initFromDict`'s skirmish branch runs here, after
            // `startNewGame`'s `validateSides` and before the player is
            // initialised from the side (`reference/ea-GameLogic.cpp:1485-1492`,
            // `reference/ea-Player.cpp:892-998`).
            let mut qualified = None;
            if let Some(stage) = skirmish_stage.as_mut() {
                if let Some(slot) = stage
                    .slots
                    .iter()
                    .find(|slot| ascii(slot, player_name_key).as_deref() == Some(name.as_slice()))
                    .cloned()
                {
                    let start_index_key = ctx.name_keys.name_to_key(b"multiplayerStartIndex");
                    let start_index = int(&slot, start_index_key).unwrap_or(0).max(0) as u32;
                    qualified = crate::game_logic::add_skirmish_player_side(
                        sides,
                        &mut stage.sides,
                        &stage.teams,
                        &slot,
                        start_index,
                        ctx,
                    )?;
                }
            }

            let p = self.player_count;
            self.player_count += 1;
            self.init_from_dict(p, &sides.sides[side].dict, ctx, qualified.as_deref());
            let key = ctx.name_keys.name_to_key(b"multiplayerIsLocal");
            if boolean(&sides.sides[side].dict, key).unwrap_or(false) {
                self.local = p;
                self.local_slot_num = p as i32;
                set_local = true;
            }
            if !set_local && !ctx.network {
                let key = ctx.name_keys.name_to_key(b"playerIsHuman");
                if boolean(&sides.sides[side].dict, key).unwrap_or(false) {
                    self.local = p;
                    self.local_slot_num = p as i32;
                    set_local = true;
                }
            }
            self.players[p].build_list = std::mem::take(&mut sides.sides[side].build_list);
            side += 1;
        }

        // Otherwise the first player after the neutral one is made human,
        // if there are two sides, counting by side: a player not in use
        // can be picked.
        if !set_local && sides.sides.len() > 1 {
            self.players[1].set_player_type(PlayerType::Human, false, false);
            self.local = 1;
            self.local_slot_num = 1;
        }

        self.init_teams_from_sides(teams, sides, ctx);

        for side in &sides.sides {
            let key = ctx.name_keys.name_to_key(b"playerName");
            let name = ascii(&side.dict, key).unwrap_or_default();
            let key = ctx.name_keys.name_to_key(&name);
            let p = self
                .find_player_with_name_key(key)
                .ok_or_else(|| invalid("a side's player is missing"))?;
            for (list, relationship) in [
                (&b"playerEnemies"[..], Relationship::Enemies),
                (b"playerAllies", Relationship::Allies),
            ] {
                let key = ctx.name_keys.name_to_key(list);
                let names = ascii(&side.dict, key).unwrap_or_default();
                for token in names
                    .split(|c| b" \n\r\t".contains(c))
                    .filter(|token| !token.is_empty())
                {
                    let key = ctx.name_keys.name_to_key(token);
                    if let Some(p2) = self.find_player_with_name_key(key) {
                        self.players[p].set_player_relationship(p2, relationship);
                    }
                }
            }
            self.players[p].set_player_relationship(p, Relationship::Allies);
            if p != 0 {
                self.players[p].set_player_relationship(0, Relationship::Neutral);
            }
            self.set_default_team(p, teams, ctx.name_keys);
        }
        Ok(())
    }

    /// `init`: one player in use, each reinitialized as neutral, the
    /// neutral player local.
    fn init(&mut self, ctx: &mut NewGameContext<'_>) {
        self.player_count = 1;
        for player in &mut self.players {
            player.init(None, ctx);
        }
        self.local = 0;
        self.local_slot_num = -1;
        self.single_alliance_remaining = false;
        self.end_frame = 0;
        self.is_defeated = [false; MAX_PLAYER_COUNT];
        self.local_player_defeated = false;
    }

    /// `Player::initFromDict`.
    fn init_from_dict(
        &mut self,
        p: usize,
        dict: &Dict,
        ctx: &mut NewGameContext<'_>,
        qualified_name: Option<&[u8]>,
    ) {
        let key =
            |ctx: &mut NewGameContext<'_>, name: &str| ctx.name_keys.name_to_key(name.as_bytes());
        let faction_key = key(ctx, "playerFaction");
        let faction = ascii(dict, faction_key).unwrap_or_default();
        let faction = ctx.name_keys.name_to_key(&faction);
        let found = ctx.player_templates.find_index(faction, ctx.name_keys);
        let store = &*ctx.player_templates;
        let template = found.map(|index| (index, store.templates[index].clone()));
        let global_difficulty = self.global_difficulty;
        let player = &mut self.players[p];
        player.init(template.as_ref().map(|(i, t)| (*i, t)), ctx);
        player.tunnel_system = Some(TunnelTracker::default());

        player.display_name = unicode(dict, key(ctx, "playerDisplayName")).unwrap_or_default();
        // `initFromDict` keys the player by the side's unqualified `pname`;
        // a skirmish computer later changes only `m_playerName`.
        let name = ascii(dict, key(ctx, "playerName")).unwrap_or_default();
        player.name_key = ctx.name_keys.name_to_key(&name);
        player.name = name;

        // `Player::initFromDict`'s skirmish branch. The saved skirmish
        // sides are staged until `new_game`; a marked side that matched one
        // has its qualified `m_playerName` from `add_skirmish_player_side`.
        // A marked side with no saved skirmish side of its faction is the
        // original's `forceHuman` fallback. `ForceSkirmishAI` still makes
        // every computer a skirmish player.
        let marked_skirmish = boolean(dict, key(ctx, "playerIsSkirmish")).unwrap_or(false);
        let skirmish = marked_skirmish && qualified_name.is_some();
        let force_human = marked_skirmish && !skirmish;
        if boolean(dict, key(ctx, "playerIsHuman")).unwrap_or(false) || force_human {
            player.set_player_type(PlayerType::Human, false, false);
            if boolean(dict, key(ctx, "playerIsPreorder")).unwrap_or(false) {
                player.is_preorder = true;
            }
        } else {
            player.set_player_type(PlayerType::Computer, skirmish, ctx.force_skirmish_ai);
            // The `AIPlayer` constructor's `m_difficulty`: the script
            // engine's global difficulty (`ea-AIPlayer.cpp:104`).
            if let Some(ai) = player.ai.as_mut() {
                ai.difficulty = global_difficulty;
            }
        }
        // `initFromDict`'s skirmish branch: the slot's `skirmishDifficulty`
        // becomes the AI's difficulty; without it the AI keeps the global
        // one it was made with.
        if let Some(difficulty) = int(dict, key(ctx, "skirmishDifficulty")) {
            if let Some(ai) = player.ai.as_mut() {
                ai.difficulty = difficulty;
            }
        }
        if let (true, Some(qualified)) = (skirmish, qualified_name) {
            // Retail sets `m_playerName` to the qualified skirmish side's
            // name but leaves `m_playerNameKey` at the slot's `pname`, so
            // teams copied with that unqualified owner find this player.
            player.name = qualified.to_vec();
        }
        player.mp_start_index = int(dict, key(ctx, "multiplayerStartIndex")).unwrap_or(0);

        // `Handicap::readFromDict`.
        for (i, kind) in HANDICAP_TYPE_NAMES.iter().enumerate() {
            for (j, thing) in HANDICAP_THING_NAMES.iter().enumerate() {
                let name = format!("HANDICAP_{kind}_{thing}");
                if let Some(value) = real(dict, key(ctx, &name)) {
                    player.handicap[i][j] = value;
                }
            }
        }

        // `initFromDict` resets both relationship maps.
        player.relations.clear();
        player.team_relations.clear();
        if let Some(color) = int(dict, key(ctx, "playerColor")) {
            player.color = color as u32 | 0xff00_0000;
            player.night_color = player.color;
        }
        if let Some(color) = int(dict, key(ctx, "playerNightColor")) {
            player.night_color = color as u32 | 0xff00_0000;
        }
        if let Some(money) = int(dict, key(ctx, "playerStartMoney")) {
            // `Money::deposit` takes it unsigned.
            player.money = player.money.wrapping_add(money as u32);
        }
    }

    /// `TeamFactory::initFromSides`: a prototype for each team, owned by
    /// the player named (the neutral player when there is none), and the
    /// inactive team of each singleton.
    fn init_teams_from_sides(
        &mut self,
        teams: &mut TeamFactory,
        sides: &SidesList,
        ctx: &mut NewGameContext<'_>,
    ) {
        teams.clear();
        for dict in &sides.teams {
            let name_keys = &mut *ctx.name_keys;
            let name = ascii(dict, name_keys.name_to_key(b"teamName")).unwrap_or_default();
            let owner = ascii(dict, name_keys.name_to_key(b"teamOwner")).unwrap_or_default();
            let key = name_keys.name_to_key(b"teamIsSingleton");
            let singleton = boolean(dict, key).unwrap_or(false);
            let owner_key = name_keys.name_to_key(&owner);
            let owner = self.find_player_with_name_key(owner_key).unwrap_or(0);
            let template = TeamTemplateInfo::new(dict, name_keys, ctx.waypoints);
            let proto = teams.add_prototype(name.clone(), owner, singleton, template, name_keys);
            let list = &mut self.players[owner].team_prototypes;
            if !list.contains(&proto) {
                list.push(proto);
            }
            if singleton {
                teams.create_inactive_team(&name, name_keys);
            }
        }
    }

    /// `validateTeam`: the team `owner` names (see
    /// [`TeamFactory::find_team`], which can create one), else the neutral
    /// player's default team.
    pub fn validate_team(
        &self,
        owner: &[u8],
        teams: &mut TeamFactory,
        name_keys: &mut NameKeyGenerator,
    ) -> Option<usize> {
        teams
            .find_team(owner, name_keys)
            .or(self.players[0].default_team)
    }

    /// `Player::setDefaultTeam`: the team named `team<m_playerName>`
    /// (`team` plus the qualified name of a skirmish computer), activated.
    fn set_default_team(
        &mut self,
        p: usize,
        teams: &mut TeamFactory,
        name_keys: &mut NameKeyGenerator,
    ) {
        let mut name = b"team".to_vec();
        name.extend_from_slice(&self.players[p].name);
        if let Some(team) = teams.find_team(&name, name_keys) {
            self.players[p].default_team = Some(team);
            teams.teams[team].set_active();
        }
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron_dunes_core::dict::DictValue;
    use iron_dunes_data::GameData;
    use iron_dunes_formats::ini::LoadType;

    /// `initFromDict`'s skirmish branch stores `skirmishDifficulty` on the
    /// player's AI (`reference/ea-Player.cpp:908-917`), where
    /// `getPlayerDifficulty` and the skirmish AI read it.
    #[test]
    fn init_from_dict_reads_the_skirmish_difficulty() {
        let mut data = GameData::default();
        data.load_ini(
            b"PlayerTemplate FactionAmerica\n  Side = America\n  PlayableSide = Yes\nEnd\n",
            LoadType::Overwrite,
            None,
        )
        .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let name = keys.name_to_key(b"playerName");
        let faction = keys.name_to_key(b"playerFaction");
        let is_skirmish = keys.name_to_key(b"playerIsSkirmish");
        let difficulty = keys.name_to_key(b"skirmishDifficulty");
        let mut dict = Dict::default();
        dict.set(name, DictValue::AsciiString(b"AI1".to_vec()));
        dict.set(faction, DictValue::AsciiString(b"FactionAmerica".to_vec()));
        dict.set(is_skirmish, DictValue::Bool(true));
        dict.set(difficulty, DictValue::Int(2));

        let mut players = PlayerList::new(&mut keys);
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
        players.init(&mut game);
        players.init_from_dict(1, &dict, &mut game, Some(b"AI1"));

        let player = &players.players[1];
        assert_eq!(player.player_type, PlayerType::Computer);
        assert_eq!(player.ai.as_ref().expect("a skirmish AI").difficulty, 2);
        assert_eq!(player.get_player_difficulty(DIFFICULTY_NORMAL), 2);

        // A player without an AI falls back to the global difficulty.
        assert_eq!(
            players.players[0].get_player_difficulty(DIFFICULTY_HARD),
            DIFFICULTY_HARD
        );
    }

    /// The `AIPlayer` constructor takes the script engine's global
    /// difficulty (`reference/ea-AIPlayer.cpp:104`), which `prepareNewGame`
    /// set from `MSG_NEW_GAME` before the players were made: a campaign
    /// computer side on a hard game plays hard.
    #[test]
    fn a_computer_side_starts_at_the_global_difficulty() {
        let mut data = GameData::default();
        data.load_ini(
            b"PlayerTemplate FactionAmerica\n  Side = America\n  PlayableSide = Yes\nEnd\n",
            LoadType::Overwrite,
            None,
        )
        .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let name = keys.name_to_key(b"playerName");
        let faction = keys.name_to_key(b"playerFaction");
        let mut dict = Dict::default();
        dict.set(name, DictValue::AsciiString(b"Enemy".to_vec()));
        dict.set(faction, DictValue::AsciiString(b"FactionAmerica".to_vec()));

        let mut players = PlayerList::new(&mut keys);
        players.global_difficulty = DIFFICULTY_HARD;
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
        players.init(&mut game);
        players.init_from_dict(1, &dict, &mut game, None);

        let player = &players.players[1];
        let ai = player.ai.as_ref().expect("a campaign AI");
        assert_eq!(ai.kind, AiKind::Campaign);
        assert_eq!(ai.difficulty, DIFFICULTY_HARD);
        assert_eq!(
            player.get_player_difficulty(DIFFICULTY_NORMAL),
            DIFFICULTY_HARD
        );
    }
}
