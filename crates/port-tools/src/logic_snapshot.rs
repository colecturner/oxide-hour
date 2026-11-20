// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The live logic's snapshot for LAN desync recovery: the boundary the
//! network's `recovery::StateSnapshot` asks of the save system, over
//! [`oxide_hour_logic::snapshot::save`] and
//! [`oxide_hour_logic::snapshot::load`].
//!
//! [`LogicSnapshot`] borrows a running game's logic between frames. Its
//! `capture`, `restore` and `crc` have the trait's signatures, so the
//! network side implements the trait by forwarding to them.
use crate::save_game::CampaignBlock;
use oxide_hour_data::ai_data::AiData;
use oxide_hour_logic::object::{NewObjectContext, ObjectList};
use oxide_hour_logic::snapshot::{self, GameState};
use oxide_hour_map::polygon_trigger::PolygonTrigger;
use oxide_hour_map::terrain_logic::Waypoint;
use std::io;

/// A running game's logic, borrowed between two frames.
pub struct LogicSnapshot<'s, 'c> {
    pub list: &'s mut ObjectList,
    pub ctx: &'s mut NewObjectContext<'c>,
    /// The map's polygon triggers.
    pub triggers: &'s [PolygonTrigger],
    /// The map's waypoints.
    pub waypoints: &'s [Waypoint],
    /// The map's AI data overrides, as the CRC writes them.
    pub ai_overrides: &'s [AiData],
    /// The loaded `AIData` behind the overrides (`None`: `ctx.ai_data`).
    pub ai_base: Option<&'s AiData>,
    /// The game's secret unit content, which a snapshot of a game that
    /// loaded it needs (`oxide_hour_logic::kaiju`); `None` refuses one.
    pub kaiju: Option<&'c oxide_hour_logic::kaiju::KaijuCell<'c>>,
}

fn with_state<R>(
    s: &mut LogicSnapshot<'_, '_>,
    body: impl FnOnce(&mut GameState<'_, '_>) -> R,
) -> R {
    let mut campaign = CampaignBlock::default();
    body(&mut GameState {
        list: s.list,
        ctx: s.ctx,
        triggers: s.triggers,
        waypoints: s.waypoints,
        // A LAN game has no campaign and no rank points to add.
        campaign: &mut campaign,
        rank_points_to_add: 0,
    })
}

impl LogicSnapshot<'_, '_> {
    /// The full logic state before `frame` runs, as [`snapshot::save`]
    /// writes it. Changes nothing. A save that fails gives no bytes, which
    /// no peer can restore.
    pub fn capture(&mut self, frame: u32) -> Vec<u8> {
        if self.ctx.frame != frame {
            eprintln!(
                "snapshot: capturing frame {frame} while the logic is at {}",
                self.ctx.frame
            );
        }
        match with_state(self, snapshot::save_reporting) {
            Ok((bytes, missing)) => {
                if !missing.is_empty() {
                    eprintln!(
                        "snapshot: {} module classes saved without their state",
                        missing.len()
                    );
                }
                bytes
            }
            Err(e) => {
                eprintln!("snapshot: capture of frame {frame} failed: {e}");
                Vec::new()
            }
        }
    }

    /// Replaces the logic with `bytes` from [`LogicSnapshot::capture`] of
    /// `frame` on another peer; the logic then runs `frame` next. On an
    /// error the logic is put back as it was.
    pub fn restore(&mut self, frame: u32, bytes: &[u8]) -> io::Result<()> {
        let backup = with_state(self, snapshot::save)?;
        oxide_hour_logic::kaiju::prepare_snapshot(self.kaiju, self.ctx, bytes)?;
        let result = with_state(self, |state| snapshot::load(state, bytes)).and_then(|_| {
            if self.ctx.frame == frame {
                Ok(())
            } else {
                Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("the snapshot is of frame {}, not {frame}", self.ctx.frame),
                ))
            }
        });
        if let Err(e) = result {
            with_state(self, |state| snapshot::load(state, &backup))?;
            return Err(e);
        }
        Ok(())
    }

    /// `GameLogic::getCRC` of the current state, as the CRC exchange
    /// computes it.
    pub fn crc(&self) -> u32 {
        let list = &*self.list;
        oxide_hour_logic::logic_crc::logic_crc(
            list,
            self.ctx.weapons,
            self.ctx.random,
            self.ctx.players,
            self.ai_base.unwrap_or(self.ctx.ai_data),
            self.ai_overrides,
            &mut |crc| oxide_hour_logic::ai_crc::crc_ai_groups(&list.ai_groups, crc),
        )
    }
}
