// Based on EA's Energy.cpp and Player.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A player's `Energy`: the power its finished objects produce and consume.
//! Every change runs `Player::onPowerBrownOutChange`, which takes the radar
//! from a player short of power and disables its powered objects. Nothing
//! sabotages power yet.

use crate::game_logic::is_kind_of;
use crate::object::{NewObjectContext, ObjectList};
use crate::player::Player;
use crate::properties::{clear_disabled, set_disabled};
use crate::upgrade::controlling_player;

/// `DISABLED_UNDERPOWERED`.
const DISABLED_UNDERPOWERED: usize = 6;

impl Player {
    /// `Energy::getEnergySupplyRatio`.
    pub fn energy_supply_ratio(&self) -> f32 {
        if self.energy_consumption == 0 {
            return self.energy_production as f32;
        }
        self.energy_production as f32 / self.energy_consumption as f32
    }

    /// `Player::hasRadar`: a brownout takes the radar away unless a
    /// disable-proof radar remains, and the player must still own one.
    pub fn has_radar(&self) -> bool {
        !(self.radar_disabled && self.disable_proof_radar_count == 0) && self.radar_count > 0
    }

    /// `Player::disableRadar`; the "radar offline" sound is not logical.
    pub fn disable_radar(&mut self) {
        self.radar_disabled = true;
    }

    /// `Player::enableRadar`; the "radar online" sound is not logical.
    pub fn enable_radar(&mut self) {
        self.radar_disabled = false;
    }
}

/// `Object::friend_adjustPowerForPlayer` and `objectEnteringInfluence` or
/// `objectLeavingInfluence`: disabledness only affects producers.
pub(crate) fn adjust_power_for_player(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    player: usize,
    incoming: bool,
) {
    let o = &list.objects[object];
    let energy = ctx.things.templates[o.template].energy_production;
    if o.disabled_mask != 0 && energy > 0 {
        return;
    }
    adjust_power(list, ctx, player, energy, incoming);
}

/// `Energy::adjustPower`: production if positive, else consumption; each
/// change of either, which `adding` makes in the direction it says, runs
/// `onPowerBrownOutChange`.
pub fn adjust_power(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    delta: i32,
    adding: bool,
) {
    if delta == 0 {
        return;
    }
    let sign = if adding { 1 } else { -1 };
    let p = &mut ctx.players.players[player];
    if delta > 0 {
        p.energy_production += sign * delta;
    } else {
        p.energy_consumption -= sign * delta;
    }
    let brown_out = p.energy_production < p.energy_consumption;
    if brown_out {
        p.disable_radar();
    } else {
        p.enable_radar();
    }
    for object in 0..list.objects.len() {
        if !list.is_live(object)
            || controlling_player(list, ctx, object) != player
            || !is_kind_of(
                &ctx.things.templates[list.objects[object].template],
                "POWERED",
            )
        {
            continue;
        }
        if brown_out {
            set_disabled(list, object, DISABLED_UNDERPOWERED, ctx);
        } else {
            clear_disabled(list, object, DISABLED_UNDERPOWERED, ctx);
        }
    }
}
