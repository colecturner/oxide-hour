// Based on EA's Energy.cpp and Player.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A player's `Energy`: the power its finished objects produce and consume.
//! Every change and a saboteur's power-outage timer run
//! `Player::onPowerBrownOutChange`, which takes the radar from a player
//! short of power and disables its powered objects.

use crate::game_logic::is_kind_of;
use crate::object::{NewObjectContext, ObjectList};
use crate::player::Player;
use crate::properties::{clear_disabled, set_disabled};
use crate::upgrade::controlling_player;

/// `DISABLED_UNDERPOWERED`.
const DISABLED_UNDERPOWERED: usize = 6;

impl Player {
    /// `Energy::getEnergySupplyRatio`'s production/consumption ratio, without
    /// the sabotage timer; use [`Self::energy_supply_ratio_at`] where the
    /// game frame is known.
    pub fn energy_supply_ratio(&self) -> f32 {
        if self.energy_consumption == 0 {
            return self.energy_production as f32;
        }
        self.energy_production as f32 / self.energy_consumption as f32
    }

    /// `Energy::getEnergySupplyRatio`: a sabotaged player has no supply
    /// until the frame its outage ends, which still counts as powered.
    pub fn energy_supply_ratio_at(&self, frame: u32) -> f32 {
        if frame < self.power_sabotaged_till_frame {
            return 0.0;
        }
        self.energy_supply_ratio()
    }

    /// `Player::hasRadar`: a brownout takes the radar away unless a
    /// disable-proof radar remains, and the player must still own one.
    pub fn has_radar(&self) -> bool {
        !(self.radar_disabled && self.disable_proof_radar_count == 0) && self.radar_count > 0
    }

    /// `Player::disableRadar`; whether the player just lost radar, for
    /// the "radar offline" sound.
    pub fn disable_radar(&mut self) -> bool {
        let had = self.has_radar();
        self.radar_disabled = true;
        had && !self.has_radar()
    }

    /// `Player::enableRadar`; whether the player just got radar, for the
    /// "radar online" sound.
    pub fn enable_radar(&mut self) -> bool {
        let had = self.has_radar();
        self.radar_disabled = false;
        !had && self.has_radar()
    }

    /// `Energy::hasSufficientPower`: enough production for everything
    /// consuming power, and no active power sabotage.
    pub fn has_sufficient_power(&self, frame: u32) -> bool {
        if frame < self.power_sabotaged_till_frame {
            return false;
        }
        self.energy_production >= self.energy_consumption
    }

    /// `Energy::setPowerSabotagedTillFrame`.
    pub fn set_power_sabotaged_till_frame(&mut self, frame: u32) {
        self.power_sabotaged_till_frame = frame;
    }

    /// `Player::onPowerBrownOutChange`: the radar restriction and every
    /// `POWERED` object the player controls.
    pub fn on_power_brown_out_change(
        list: &mut ObjectList,
        ctx: &mut NewObjectContext<'_>,
        player: usize,
        brown_out: bool,
    ) {
        let edge = if brown_out {
            ctx.players.players[player].disable_radar()
        } else {
            ctx.players.players[player].enable_radar()
        };
        if edge {
            crate::player::radar_edge_sound(list, ctx, player, !brown_out);
        }
        let slots: Vec<usize> = list.slots().collect();
        for object in slots {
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
    let frame = ctx.frame;
    let p = &mut ctx.players.players[player];
    if delta > 0 {
        p.energy_production += sign * delta;
    } else {
        p.energy_consumption -= sign * delta;
    }
    let brown_out = !p.has_sufficient_power(frame);
    Player::on_power_brown_out_change(list, ctx, player, brown_out);
}
