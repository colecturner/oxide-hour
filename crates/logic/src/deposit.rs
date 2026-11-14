// Based on EA's AutoDepositUpdate.cpp, Money.cpp and ScoreKeeper.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AutoDepositUpdate`: money paid to the controlling player at a fixed
//! interval.
use crate::fx_events::FxEvent;
use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList, CONSTRUCTION_COMPLETE};
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::{controlling_player, template_mask, UpgradeMask};
use iron_dunes_data::module::AutoDepositUpdateModuleData;

/// `AutoDepositUpdate`'s state.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoDeposit {
    /// `m_depositOnFrame`: the constructor's frame plus the timing.
    pub deposit_on_frame: u32,
    pub award_initial_capture_bonus: bool,
    pub initialized: bool,
}

impl AutoDeposit {
    pub(crate) fn new(data: &AutoDepositUpdateModuleData, now: u32) -> Self {
        Self {
            deposit_on_frame: now.wrapping_add(data.deposit_frame),
            award_initial_capture_bonus: false,
            initialized: false,
        }
    }
}

/// `awardInitialCaptureBonus`: the deposit frame starts over, and the bonus
/// is paid once, if there is one and the first deposit frame has passed.
pub(crate) fn award_initial_capture_bonus(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    player: usize,
    data: &AutoDepositUpdateModuleData,
) {
    // `Player::becomingTeamMember` calls `Object::findUpdateModule`, which
    // returns the first matching module in the behavior array. A later
    // duplicate must not reset its timer or award its own bonus.
    if list.objects[object].modules[..module]
        .iter()
        .any(|m| matches!(&m.state, ModuleState::AutoDeposit(_)))
    {
        return;
    }
    let now = ctx.frame;
    let ModuleState::AutoDeposit(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AutoDepositUpdate module");
    };
    state.deposit_on_frame = now.wrapping_add(data.deposit_frame);
    if !state.award_initial_capture_bonus || data.initial_capture_bonus <= 0 {
        return;
    }
    state.award_initial_capture_bonus = false;
    let bonus = data.initial_capture_bonus;
    let p = &mut ctx.players.players[player];
    p.money = p.money.wrapping_add(bonus as u32);
    p.money_earned = p.money_earned.wrapping_add(bonus);
    // The bonus floating 10 over the object.
    let [x, y, z] = list.objects[object].position;
    list.fx_events.push(FxEvent::FloatingCash {
        amount: bonus,
        position: [x, y, z + 10.0],
        color: ctx.players.players[player].color | 0xe600_0000,
        only_for: None,
        jitter: [0.0; 2],
    });
}

/// `AutoDepositUpdate::update`, every frame: once the deposit frame has
/// come, the next is set (the first time also allowing the capture
/// bonus), and a complete object of a player other than the neutral one
/// deposits its amount plus the upgrade boost, and records its floating
/// text for the client. The deposit's sound and the academy's income
/// record (advice for the user interface) are not modelled.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &AutoDepositUpdateModuleData,
) -> u32 {
    let now = ctx.frame;
    let ModuleState::AutoDeposit(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AutoDepositUpdate module");
    };
    if now < state.deposit_on_frame {
        return UPDATE_SLEEP_NONE;
    }
    if !state.initialized {
        state.award_initial_capture_bonus = true;
        state.initialized = true;
    }
    state.deposit_on_frame = now.wrapping_add(data.deposit_frame);
    let player = controlling_player(list, ctx, object);
    if player == 0 || data.deposit_amount <= 0 {
        return UPDATE_SLEEP_NONE;
    }
    if list.objects[object].construction_percent != CONSTRUCTION_COMPLETE {
        return UPDATE_SLEEP_NONE;
    }
    let amount = data
        .deposit_amount
        .wrapping_add(upgraded_supply_boost(list, ctx, player, data));
    if data.is_actual_money {
        let player = &mut ctx.players.players[player];
        // Money::deposit takes it unsigned.
        player.money = player.money.wrapping_add(amount as u32);
        player.money_earned = player.money_earned.wrapping_add(data.deposit_amount);
    }
    // The amount floating 10 over the object; a structure's somewhere
    // over its middle.
    if amount > 0 {
        let o = &list.objects[object];
        let [x, y, z] = o.position;
        let jitter = if is_kind_of(&ctx.things.templates[o.template], "STRUCTURE") {
            [o.geometry.major_radius * 0.3, o.geometry.minor_radius * 0.3]
        } else {
            [0.0; 2]
        };
        list.fx_events.push(FxEvent::FloatingCash {
            amount,
            position: [x, y, z + 10.0],
            color: ctx.players.players[player].color | 0xe600_0000,
            only_for: crate::dock::hidden_cash(list, ctx, object),
            jitter,
        });
    }
    UPDATE_SLEEP_NONE
}

/// `getUpgradedSupplyBoost`: the first pair whose upgrade the player has
/// completed gives its boost. The upgrade is a function `static`, looked
/// up from the first pair the function ever reaches and then compared
/// for every pair of every module.
fn upgraded_supply_boost(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    data: &AutoDepositUpdateModuleData,
) -> i32 {
    for pair in &data.upgrade_boost {
        let mask: Option<UpgradeMask> = *list.auto_deposit_boost_upgrade.get_or_insert_with(|| {
            ctx.upgrades
                .find(&pair.upgrade_type, ctx.name_keys)
                .map(template_mask)
        });
        if mask.is_some_and(|m| ctx.players.players[player].upgrades_completed & m != 0) {
            return pair.amount;
        }
    }
    0
}
