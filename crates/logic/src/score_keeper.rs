// Based on EA's ScoreKeeper.cpp and .h; see reference/ea-ScoreKeeper.cpp.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A player's `ScoreKeeper`: what it built, lost, destroyed and captured,
//! and the money it spent, for the score screen. Nothing in the logic
//! reads it and `ScoreKeeper::crc` is empty
//! (`reference/ea-ScoreKeeper.cpp:399-402`), so keeping it changes no
//! logic state. `m_totalMoneyEarned` stays [`crate::player::Player::money_earned`].

use std::collections::BTreeMap;

use oxide_hour_data::thing::ThingTemplate;

use crate::game_logic::is_kind_of;
use crate::object::{NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION};
use crate::player::MAX_PLAYER_COUNT;

/// The counters and per-template counts. The maps key template indices
/// (the original's `ThingTemplate` pointers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreKeeper {
    pub total_money_spent: i32,
    pub total_units_destroyed: [i32; MAX_PLAYER_COUNT],
    pub total_units_built: i32,
    pub total_units_lost: i32,
    pub total_buildings_destroyed: [i32; MAX_PLAYER_COUNT],
    pub total_buildings_built: i32,
    pub total_buildings_lost: i32,
    pub total_tech_buildings_captured: i32,
    pub total_faction_buildings_captured: i32,
    pub my_player_index: usize,
    pub objects_built: BTreeMap<usize, i32>,
    pub objects_destroyed: [BTreeMap<usize, i32>; MAX_PLAYER_COUNT],
    pub objects_lost: BTreeMap<usize, i32>,
    pub objects_captured: BTreeMap<usize, i32>,
}

impl Default for ScoreKeeper {
    fn default() -> Self {
        ScoreKeeper::new(0)
    }
}

/// `isKindOfMulti(STRUCTURE | other, NONE)`.
fn structure_and(t: &ThingTemplate, other: &str) -> bool {
    kind_of!(t, "STRUCTURE") && is_kind_of(t, other)
}

fn bump(map: &mut BTreeMap<usize, i32>, template: usize, by: i32) {
    *map.entry(template).or_insert(0) += by;
}

impl ScoreKeeper {
    /// `ScoreKeeper::reset`.
    pub fn new(player: usize) -> ScoreKeeper {
        ScoreKeeper {
            total_money_spent: 0,
            total_units_destroyed: [0; MAX_PLAYER_COUNT],
            total_units_built: 0,
            total_units_lost: 0,
            total_buildings_destroyed: [0; MAX_PLAYER_COUNT],
            total_buildings_built: 0,
            total_buildings_lost: 0,
            total_tech_buildings_captured: 0,
            total_faction_buildings_captured: 0,
            my_player_index: player,
            objects_built: BTreeMap::new(),
            objects_destroyed: std::array::from_fn(|_| BTreeMap::new()),
            objects_lost: BTreeMap::new(),
            objects_captured: BTreeMap::new(),
        }
    }

    /// `addMoneySpent`.
    pub fn add_money_spent(&mut self, money: i32) {
        self.total_money_spent = self.total_money_spent.wrapping_add(money);
    }

    /// `addObjectBuilt` (`by` 1) and `removeObjectBuilt` (`by` -1): a
    /// scoring or score-create structure, or scoring infantry or vehicle.
    fn built(&mut self, t: &ThingTemplate, template: usize, by: i32) {
        let counted = if structure_and(t, "SCORE") || structure_and(t, "SCORE_CREATE") {
            self.total_buildings_built += by;
            true
        } else if (kind_of!(t, "INFANTRY") || kind_of!(t, "VEHICLE"))
            && (kind_of!(t, "SCORE") || kind_of!(t, "SCORE_CREATE"))
        {
            self.total_units_built += by;
            true
        } else {
            false
        };
        if counted {
            bump(&mut self.objects_built, template, by);
        }
    }

    /// `addObjectCaptured`: any structure, a scoring one being a faction
    /// building.
    fn captured(&mut self, t: &ThingTemplate, template: usize) {
        if !kind_of!(t, "STRUCTURE") {
            return;
        }
        if kind_of!(t, "SCORE") {
            self.total_faction_buildings_captured += 1;
        } else {
            self.total_tech_buildings_captured += 1;
        }
        bump(&mut self.objects_captured, template, 1);
    }

    /// `addObjectDestroyed` and `addObjectLost`'s shared test: a finished
    /// scoring or score-destroy structure, or such infantry or vehicle.
    /// `Some(true)` for a building, `Some(false)` for a unit.
    fn destroy_kind(t: &ThingTemplate, status: u128) -> Option<bool> {
        let finished = status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0;
        if structure_and(t, "SCORE") || structure_and(t, "SCORE_DESTROY") {
            finished.then_some(true)
        } else if (kind_of!(t, "INFANTRY") || kind_of!(t, "VEHICLE"))
            && (kind_of!(t, "SCORE") || kind_of!(t, "SCORE_DESTROY"))
        {
            finished.then_some(false)
        } else {
            None
        }
    }

    /// `calculateScore`: a hundred for each unit and building built and
    /// each one of another player destroyed, plus the money earned.
    pub fn calculate_score(&self, money_earned: i32) -> i32 {
        let mut score = 0i32;
        score = score.wrapping_add(self.total_units_built.wrapping_mul(100));
        score = score.wrapping_add(money_earned);
        score = score.wrapping_add(self.total_buildings_built.wrapping_mul(100));
        for i in 0..MAX_PLAYER_COUNT {
            if i == self.my_player_index {
                continue;
            }
            score = score.wrapping_add(self.total_units_destroyed[i].wrapping_mul(100));
            score = score.wrapping_add(self.total_buildings_destroyed[i].wrapping_mul(100));
        }
        score
    }

    /// `getTotalUnitsDestroyed`, counting every player's (own included).
    pub fn total_units_destroyed(&self) -> i32 {
        self.total_units_destroyed.iter().sum()
    }

    /// `getTotalBuildingsDestroyed`, counting every player's.
    pub fn total_buildings_destroyed(&self) -> i32 {
        self.total_buildings_destroyed.iter().sum()
    }
}

/// `addObjectBuilt` on `player`'s keeper for `object`, unless scoring is
/// off (`GameLogic::isScoringEnabled`).
pub(crate) fn add_object_built(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    object: usize,
) {
    if !ctx.players.scoring_enabled {
        return;
    }
    let template = list.objects[object].template;
    let t = &ctx.things.templates[template];
    ctx.players.players[player]
        .score_keeper
        .built(t, template, 1);
}

/// `removeObjectBuilt`.
pub(crate) fn remove_object_built(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    object: usize,
) {
    if !ctx.players.scoring_enabled {
        return;
    }
    let template = list.objects[object].template;
    let t = &ctx.things.templates[template];
    ctx.players.players[player]
        .score_keeper
        .built(t, template, -1);
}

/// `Player::onStructureConstructionComplete`'s score: unless rebuilt, the
/// structure counts as built and its `calcCostToBuild` as spent (the
/// spending is kept even with scoring off).
pub(crate) fn structure_completed(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    structure: usize,
    is_rebuild: bool,
) {
    if is_rebuild {
        return;
    }
    add_object_built(list, ctx, player, structure);
    let cost = crate::ai_player::calc_cost_to_build(ctx, player, list.objects[structure].template);
    ctx.players.players[player]
        .score_keeper
        .add_money_spent(cost);
}

/// `addMoneySpent` on `player`'s keeper.
pub(crate) fn add_money_spent(ctx: &mut NewObjectContext<'_>, player: usize, money: i32) {
    ctx.players.players[player]
        .score_keeper
        .add_money_spent(money);
}

/// `addObjectCaptured` on the new owner's keeper.
pub(crate) fn add_object_captured(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    object: usize,
) {
    if !ctx.players.scoring_enabled {
        return;
    }
    let template = list.objects[object].template;
    let t = &ctx.things.templates[template];
    ctx.players.players[player]
        .score_keeper
        .captured(t, template);
}

/// `addObjectLost` on the victim's controller's keeper.
pub(crate) fn add_object_lost(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    victim: usize,
) {
    if !ctx.players.scoring_enabled {
        return;
    }
    let o = &list.objects[victim];
    let t = &ctx.things.templates[o.template];
    let Some(building) = ScoreKeeper::destroy_kind(t, o.status) else {
        return;
    };
    let keeper = &mut ctx.players.players[player].score_keeper;
    if building {
        keeper.total_buildings_lost += 1;
    } else {
        keeper.total_units_lost += 1;
    }
    bump(&mut keeper.objects_lost, o.template, 1);
}

/// `addObjectDestroyed` on the killer's controller's keeper, counted
/// against the victim's controller.
pub(crate) fn add_object_destroyed(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    victim: usize,
    victim_player: usize,
) {
    if !ctx.players.scoring_enabled {
        return;
    }
    let o = &list.objects[victim];
    let t = &ctx.things.templates[o.template];
    let Some(building) = ScoreKeeper::destroy_kind(t, o.status) else {
        return;
    };
    let keeper = &mut ctx.players.players[player].score_keeper;
    if building {
        keeper.total_buildings_destroyed[victim_player] += 1;
    } else {
        keeper.total_units_destroyed[victim_player] += 1;
    }
    bump(&mut keeper.objects_destroyed[victim_player], o.template, 1);
}

/// `DozerAIUpdate::getIsRebuild` for the builder: only a rebuild hole's
/// worker is told to construct as a rebuild (`RebuildHoleBehavior.cpp`
/// 259-263), and it builds nothing else.
pub(crate) fn is_rebuild_worker(list: &ObjectList, builder: usize) -> bool {
    let id = list.objects[builder].id;
    list.slots().map(|slot| &list.objects[slot]).any(|o| {
        o.modules.iter().any(
            |m| matches!(&m.state, crate::module::ModuleState::RebuildHole(h) if h.worker_id == id),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_score_skips_the_players_own_losses() {
        let mut k = ScoreKeeper::new(1);
        k.total_units_built = 3;
        k.total_buildings_built = 2;
        k.total_units_destroyed[1] = 5;
        k.total_units_destroyed[2] = 4;
        k.total_buildings_destroyed[3] = 1;
        assert_eq!(k.calculate_score(250), 300 + 200 + 250 + 400 + 100);
        assert_eq!(k.total_units_destroyed(), 9);
        assert_eq!(k.total_buildings_destroyed(), 1);
    }
}
