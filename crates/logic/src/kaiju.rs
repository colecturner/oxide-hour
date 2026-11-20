// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Not in retail: Tectonyx, the port's secret unit. A player summons it
//! with [`MSG_IRONDUNES_SUMMON_KAIJU`], a game message retail does not
//! have. The client sends it only in a game every player runs on the
//! port; the logic honours it wherever it appears, so the command stream
//! alone records the summon for replays, rejoins and saves.
//!
//! A game without a summon is unchanged: the unit's templates
//! ([`CONTENT`]: its objects, weapons, powers and commands) do not
//! exist in it. They are added the first time a frame's command list holds
//! a summon, before that frame runs ([`ensure_content`], which every
//! driver calls), even when the summon is then ignored. The stores are
//! copied with the new definitions after every other, and the context
//! borrows the copies from that game's [`KaijuCell`] from then on; the
//! game data the game was started from is never changed. Whether the
//! content was asked for travels in the port's logic block, and a load
//! adds it before the objects are made ([`ensure_content_for_snapshot`]).
use crate::command_list::{CommandList, MessageArgument, ScheduledCommand};
use crate::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID, OBJECT_STATUS_DESTROYED,
};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_data::armor::ArmorStore;
use oxide_hour_data::damage_fx::DamageFxStore;
use oxide_hour_data::locomotor::LocomotorStore;
use oxide_hour_data::thing::ThingFactory;
use oxide_hour_data::weapon::WeaponStore;
use std::cell::OnceCell;
use std::collections::VecDeque;
use std::io;

/// The summon's message type, inside the network range (1001..1998) so it
/// is sent, recorded and culled from playback input as any order. Retail
/// numbers its orders up to 1098 and its debug messages from
/// `MSG_BEGIN_DEBUG_NETWORK_MESSAGES` (1900); nothing uses 1990.
// The name is kept from Iron Dunes for 1.0.0 compatibility (notes and replays name it); the
// value is what travels.
pub const MSG_IRONDUNES_SUMMON_KAIJU: i32 = 1990;

/// The unit's template name.
pub const TEMPLATE: &[u8] = b"IronDunes_Tectonyx";

/// The unit's definitions. Content version 3 (its commands, powers and
/// creature kind): any change of a stat, a name or a bone the logic reads
/// needs a new LAN capability bit, or two builds would simulate different
/// units.
pub const CONTENT: &[u8] = include_bytes!("../assets/kaiju/Tectonyx.ini");

/// The effects of the unit bursting out of the ground, retail's, drawn by
/// the client: at the summon, the artillery barrage's burst of dirt and
/// debris (with its subtle shake), the war factory's death shake (NORMAL)
/// and the dam's rubble rumble (a sound only); as the body heaves out, the
/// barrage's burst again around it ([`HEAVES`]).
const SUMMON_FX: &[&[u8]] = &[
    b"FX_ArtilleryBarrage",
    b"FX_AmericaWarFactoryDeathStart",
    b"FX_DamRubble",
];
const HEAVE_FX: &[u8] = b"FX_ArtilleryBarrage";
/// Each heave's frame of the emergence and place, from the unit, so the
/// ground breaks up all round its body while it rises.
const HEAVES: &[(u32, [f32; 2])] = &[
    (8, [30.0, 0.0]),
    (16, [-25.0, 20.0]),
    (24, [-10.0, -30.0]),
    (32, [25.0, 25.0]),
    (42, [-30.0, -5.0]),
    (52, [10.0, 30.0]),
    (62, [20.0, -25.0]),
];

/// How long the unit takes to come up: `IDTectonyx_EMER`'s 91 frames at
/// 30 fps. Until then it is held (`DISABLED_HELD`, which ends by itself),
/// unselectable and masked (as `Object::onContainedBy` makes a rider in
/// an enclosing container: no one can target it), and its draw plays the
/// emergence (`USER_1`). [`update`] lifts the rest when the hold ends.
pub const EMERGE_FRAMES: u32 = 91;
/// `OBJECT_STATUS_UNSELECTABLE`, `OBJECT_STATUS_MASKED` and
/// `OBJECT_STATUS_NO_ATTACK` (`Object::isAbleToAttack`): a hold stops it
/// moving, not aiming, and a creature need not turn its body to fire, so
/// without it the breath could start under the ground.
const EMERGING_STATUS: u128 = (1 << 4) | (1 << 6) | (1 << 22);
/// A burrow's statuses: [`EMERGING_STATUS`] less `UNSELECTABLE`, so a
/// selected unit stays selected under the ground. `GameLogic::
/// deselectObject`, run for every player whenever any object dies or is
/// sold, rebuilds each selection from its `Object::isSelectable` members
/// (`getCurrentSelectionAsAIGroup`), so an `UNSELECTABLE` digger would
/// drop out of its owner's selection at the first death nearby. Masked,
/// it still cannot be targeted, picked or attack.
const BURROW_STATUS: u128 = EMERGING_STATUS & !(1 << 4);

/// How far from the clicked spot the unit may appear.
const SEARCH_RADIUS: f32 = 200.0;

/// The unit's part of the game state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KaijuState {
    /// A frame's commands held a summon, so [`CONTENT`] was loaded (or
    /// its load was tried: a failed load is the same on every peer).
    pub attempted: bool,
    /// One bit per player index: that player has summoned.
    pub summoned: u32,
}

/// The stores with [`CONTENT`] added.
#[derive(Debug)]
pub struct KaijuContent {
    pub things: ThingFactory,
    pub weapons: WeaponStore,
    pub locomotors: LocomotorStore,
    pub armors: ArmorStore,
    pub special_powers: oxide_hour_data::special_power::SpecialPowerStore,
    pub ocls: oxide_hour_data::ocl::ObjectCreationListStore,
    pub commands: oxide_hour_data::command::CommandButtons,
    /// Where the content's load stopped, if it did. The definitions read
    /// before the error stay.
    pub error: Option<String>,
}

/// One game's copy of the stores with the unit, made at most once. A
/// driver makes it before its [`NewObjectContext`], so the context can
/// borrow from it for the rest of the game.
pub struct KaijuCell<'d> {
    content: OnceCell<KaijuContent>,
    /// The damage effects the object's modules look up (not in the
    /// context).
    damage_fxs: &'d DamageFxStore,
}

impl<'d> KaijuCell<'d> {
    pub fn new(damage_fxs: &'d DamageFxStore) -> Self {
        Self {
            content: OnceCell::new(),
            damage_fxs,
        }
    }

    /// The content, once a summon or a load asked for it.
    pub fn content(&self) -> Option<&KaijuContent> {
        self.content.get()
    }
}

/// Whether the command list the next [`crate::frame::update_frame`]
/// dispatches holds a summon: `commands` as they stand, and the
/// `scheduled` records it appends for `frame`
/// ([`crate::command_list::append_frame_commands`]).
pub fn frame_has_summon(
    commands: &CommandList,
    scheduled: Option<&VecDeque<ScheduledCommand>>,
    frame: u32,
) -> bool {
    commands
        .iter()
        .any(|m| m.kind == MSG_IRONDUNES_SUMMON_KAIJU)
        || scheduled.is_some_and(|queue| {
            queue
                .iter()
                .take_while(|c| c.frame == frame)
                .any(|c| c.message.kind == MSG_IRONDUNES_SUMMON_KAIJU)
        })
}

/// The driver's step before each frame: when the frame's commands hold a
/// summon and the game has not loaded the content yet, load it and lend
/// it to the context. Returns whether it loaded now.
pub fn before_frame<'c>(
    cell: &'c KaijuCell<'_>,
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'c>,
    commands: &CommandList,
    scheduled: Option<&VecDeque<ScheduledCommand>>,
) -> bool {
    if list.kaiju.attempted || !frame_has_summon(commands, scheduled, ctx.frame) {
        return false;
    }
    ensure_content(cell, list, ctx);
    true
}

/// Loads the content (with the game's own name keys) and lends it to the
/// context, and notes that it was asked for.
pub fn ensure_content<'c>(
    cell: &'c KaijuCell<'_>,
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'c>,
) {
    list.kaiju.attempted = true;
    let base = ctx_stores(ctx);
    let content = cell.content.get_or_init(|| load(cell, base, ctx.name_keys));
    install(content, ctx);
}

/// A snapshot's part of [`ensure_content`], before it is loaded into the
/// game: when the game that saved had asked for the content, load it here
/// with that game's name key table (the slab's, which the load restores
/// at its end), so the content's keys are the ones the saved state uses.
/// A game that already has the content keeps its own copy.
pub fn ensure_content_for_snapshot<'c>(
    cell: &'c KaijuCell<'_>,
    ctx: &mut NewObjectContext<'c>,
    bytes: &[u8],
) -> io::Result<bool> {
    if !crate::snapshot::kaiju_attempted(bytes)? {
        return Ok(false);
    }
    if let Some(content) = cell.content.get() {
        install(content, ctx);
        return Ok(true);
    }
    let mut keys = crate::world_xfer::peek_name_table(bytes)?;
    let base = ctx_stores(ctx);
    let content = cell.content.get_or_init(|| load(cell, base, &mut keys));
    install(content, ctx);
    Ok(true)
}

/// [`ensure_content_for_snapshot`] for a driver that may have no cell: a
/// snapshot that needs the content and a game without a cell is an error.
pub fn prepare_snapshot<'c>(
    cell: Option<&'c KaijuCell<'_>>,
    ctx: &mut NewObjectContext<'c>,
    bytes: &[u8],
) -> io::Result<()> {
    match cell {
        Some(cell) => ensure_content_for_snapshot(cell, ctx, bytes).map(drop),
        None if crate::snapshot::kaiju_attempted(bytes)? => Err(io::Error::other(
            "the snapshot's game loaded the secret unit, which this game cannot",
        )),
        None => Ok(()),
    }
}

/// The stores the content is added to, as the context has them.
struct BaseStores<'a> {
    things: &'a ThingFactory,
    weapons: &'a WeaponStore,
    locomotors: &'a LocomotorStore,
    armors: &'a ArmorStore,
    fx_lists: &'a oxide_hour_data::fx_list::FxListStore,
    ocls: &'a oxide_hour_data::ocl::ObjectCreationListStore,
    special_powers: &'a oxide_hour_data::special_power::SpecialPowerStore,
    sciences: &'a oxide_hour_data::science::ScienceStore,
    commands: &'a oxide_hour_data::command::CommandButtons,
    upgrades: &'a oxide_hour_data::upgrade::UpgradeCenter,
}

fn ctx_stores<'a>(ctx: &NewObjectContext<'a>) -> BaseStores<'a> {
    BaseStores {
        things: ctx.things,
        weapons: ctx.weapons,
        locomotors: ctx.locomotors,
        armors: ctx.armors,
        fx_lists: ctx.fx_lists,
        ocls: ctx.ocls,
        special_powers: ctx.special_powers,
        sciences: ctx.sciences,
        commands: ctx.commands,
        upgrades: ctx.upgrades,
    }
}

fn load(cell: &KaijuCell<'_>, base: BaseStores<'_>, keys: &mut NameKeyGenerator) -> KaijuContent {
    let mut content = KaijuContent {
        things: base.things.clone(),
        weapons: base.weapons.clone(),
        locomotors: base.locomotors.clone(),
        armors: base.armors.clone(),
        special_powers: base.special_powers.clone(),
        ocls: base.ocls.clone(),
        commands: base.commands.clone(),
        error: None,
    };
    let parts = oxide_hour_data::UnitIniParts {
        things: &mut content.things,
        weapons: &mut content.weapons,
        locomotors: &mut content.locomotors,
        armor: &mut content.armors,
        name_keys: keys,
        fx_lists: base.fx_lists,
        ocls: &mut content.ocls,
        special_powers: &mut content.special_powers,
        commands: &mut content.commands,
        upgrades: base.upgrades,
        damage_fxs: cell.damage_fxs,
        sciences: base.sciences,
    };
    if let Err(error) = oxide_hour_data::load_unit_ini(CONTENT, parts) {
        eprintln!("kaiju: the unit's content stopped loading: {error}");
        content.error = Some(error.to_string());
    }
    content
}

fn install<'c>(content: &'c KaijuContent, ctx: &mut NewObjectContext<'c>) {
    ctx.things = &content.things;
    ctx.weapons = &content.weapons;
    ctx.locomotors = &content.locomotors;
    ctx.armors = &content.armors;
    ctx.special_powers = &content.special_powers;
    ctx.ocls = &content.ocls;
    ctx.commands = &content.commands;
}

/// The summon's dispatch: one unit per player per game, for a living,
/// non-observer human player whose game loaded the content, near the
/// message's location.
pub fn dispatch_summon(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    msg: &crate::command_list::GameMessage,
) -> io::Result<()> {
    if !list.kaiju.attempted {
        return Err(io::Error::other(
            "a summon arrived before its frame loaded the unit's content \
             (the driver must call kaiju::before_frame)",
        ));
    }
    let Ok(player) = usize::try_from(msg.player) else {
        return Ok(());
    };
    if player >= ctx.players.player_count || player >= 32 {
        return Ok(());
    }
    let bit = 1u32 << player;
    if list.kaiju.summoned & bit != 0 {
        return Ok(());
    }
    {
        let p = &ctx.players.players[player];
        if p.observer || p.is_player_dead || p.ai.is_some() {
            return Ok(());
        }
    }
    if crate::dispatch::economy::has_single_player_been_defeated(list, ctx, player) {
        return Ok(());
    }
    let Some(MessageArgument::Location(mut pos)) = msg.arguments.first().cloned() else {
        return Ok(());
    };
    let Some(template) = ctx.things.find_index(TEMPLATE) else {
        // The content did not load (on every peer alike): nothing comes.
        return Ok(());
    };
    let hi = crate::partition::active_extent_hi(list.partition.active_boundary, ctx.terrain);
    if pos[0] < 0.0 || pos[1] < 0.0 || pos[0] > hi[0] || pos[1] > hi[1] {
        pos = crate::ocl::find_closest_edge_point(list, ctx, pos);
    }
    if let Some(found) =
        crate::build_assistant::find_position_around_from_angle(list, ctx, pos, SEARCH_RADIUS, 0.0)?
    {
        pos = found;
    }
    if let Some(terrain) = ctx.terrain {
        pos[2] = terrain.ground_height(pos[0], pos[1]);
    }
    let team = ctx.players.players[player].default_team;
    let object = new_object(list, ctx, template, team, 0)?;
    set_position(list, ctx, object, pos)?;
    list.objects[object].producer = INVALID_ID;
    list.kaiju.summoned |= bit;
    list.objects[object].status |= EMERGING_STATUS;
    list.objects[object].module_conditions |= crate::art::condition_bit("USER_1");
    let until = ctx.frame + EMERGE_FRAMES;
    crate::properties::set_disabled_until(
        list,
        ctx,
        object,
        oxide_hour_data::module::DISABLED_HELD,
        until,
    )?;
    for name in SUMMON_FX {
        record_fx(list, ctx, name, pos);
    }
    Ok(())
}

fn record_fx(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], pos: [f32; 3]) {
    let fx = ctx.name_keys.name_to_key(name);
    crate::fx_events::record_fx_pos(
        list,
        Some(fx),
        crate::fx_events::FxCause::KaijuSummon,
        pos,
        0.0,
        0,
    );
}

/// The burrow's mark (`IronDunes_OCL_TectonyxBurrow` leaves it where the
/// player pointed, its producer the unit).
const BURROW_MARK: &[u8] = b"IronDunes_TectonyxBurrowMark";
/// How long the unit takes to dig in: the emergence played backwards.
pub const DIG_FRAMES: u32 = EMERGE_FRAMES;
/// How far it travels under the ground each frame (120 a second), and the
/// longest it stays down travelling.
const BURROW_SPEED: f32 = 4.0;
const MAX_TRAVEL_FRAMES: u32 = 150;

/// The powers whose use the unit acts out, each with the model condition
/// its draw plays the action under (`IDTectonyx_STOM`, `IDTectonyx_ROAR`;
/// its weapons use slots A and B only, so nothing else sets these) and the
/// action's length in frames.
pub const ACTED_POWERS: [(&[u8], &str, u32); 2] = [
    (b"IronDunes_TectonyxPowerStomp", "FIRING_C", 40),
    (b"IronDunes_TectonyxPowerRoar", "PREATTACK_C", 60),
];

/// Not in retail, run each frame after the commands in a game that asked
/// for the content. A burrow's mark whose unit is gone is removed. A unit
/// with a mark that is neither digging nor rising forgets its orders and
/// digs in where it stands (`USER_2`, held and masked, still selected) for
/// [`DIG_FRAMES`] and the time it takes to travel there; when that hold
/// ends it comes up at the mark (`USER_1`, as from a summon) and the mark
/// goes. Each Tectonyx still coming up plays its heaves, and is
/// selectable, targetable and drawn as itself again once its hold has
/// ended. It reads only the objects' own saved state (the marks, `USER_1`,
/// `USER_2` and the hold's end frame), so a save or a rejoin taken mid-way
/// carries on the same.
pub fn update(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> io::Result<()> {
    if !list.kaiju.attempted {
        return Ok(());
    }
    let Some(template) = ctx.things.find_index(TEMPLATE) else {
        return Ok(());
    };
    let emerging = crate::art::condition_bit("USER_1");
    let digging = crate::art::condition_bit("USER_2");
    let held = oxide_hour_data::module::DISABLED_HELD;
    let now = ctx.frame;
    if let Some(mark) = ctx.things.find_index(BURROW_MARK) {
        let marks: Vec<usize> = list
            .registered
            .iter()
            .copied()
            .filter(|&i| {
                let o = &list.objects[i];
                o.template == mark && o.status & OBJECT_STATUS_DESTROYED == 0
            })
            .collect();
        for m in marks {
            let owner = list.find(list.objects[m].producer).filter(|&k| {
                let o = &list.objects[k];
                o.template == template
                    && !o.effectively_dead
                    && o.status & OBJECT_STATUS_DESTROYED == 0
            });
            let Some(k) = owner else {
                crate::destroy::destroy_object(list, ctx, m)?;
                continue;
            };
            let conditions = list.objects[k].module_conditions;
            if conditions & (digging | emerging) == 0 {
                let (from, to) = (list.objects[k].position, list.objects[m].position);
                let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
                let travel = ((dx * dx + dy * dy).sqrt() / BURROW_SPEED) as u32;
                crate::ai_player::ai_idle(list, ctx, k)?;
                let o = &mut list.objects[k];
                o.status |= BURROW_STATUS;
                o.module_conditions |= digging;
                let until = now + DIG_FRAMES + travel.min(MAX_TRAVEL_FRAMES);
                crate::properties::set_disabled_until(list, ctx, k, held, until)?;
                record_fx(list, ctx, HEAVE_FX, from);
            } else if conditions & digging != 0 && now >= list.objects[k].disabled_till_frame[held]
            {
                let mut pos = list.objects[m].position;
                if let Some(found) = crate::build_assistant::find_position_around_from_angle(
                    list,
                    ctx,
                    pos,
                    SEARCH_RADIUS,
                    0.0,
                )? {
                    pos = found;
                }
                if let Some(terrain) = ctx.terrain {
                    pos[2] = terrain.ground_height(pos[0], pos[1]);
                }
                set_position(list, ctx, k, pos)?;
                list.objects[k].module_conditions =
                    (list.objects[k].module_conditions & !digging) | emerging;
                crate::properties::set_disabled_until(list, ctx, k, held, now + EMERGE_FRAMES)?;
                for name in SUMMON_FX {
                    record_fx(list, ctx, name, pos);
                }
                crate::destroy::destroy_object(list, ctx, m)?;
            }
        }
    }
    let rising: Vec<usize> = list
        .registered
        .iter()
        .copied()
        .filter(|&i| {
            let o = &list.objects[i];
            o.template == template && o.module_conditions & emerging != 0
        })
        .collect();
    for i in rising {
        let until = list.objects[i].disabled_till_frame[held];
        let into = now.wrapping_sub(until.wrapping_sub(EMERGE_FRAMES));
        for &(_, [dx, dy]) in HEAVES.iter().filter(|h| h.0 == into) {
            let p = list.objects[i].position;
            record_fx(list, ctx, HEAVE_FX, [p[0] + dx, p[1] + dy, p[2]]);
        }
        if now >= until {
            let o = &mut list.objects[i];
            o.module_conditions &= !emerging;
            o.status &= !EMERGING_STATUS;
        }
    }
    act_out_powers(list, ctx, template);
    Ok(())
}

/// Each Tectonyx plays a power's action ([`ACTED_POWERS`]) for its length
/// after the power is used. A power's shared timer (every Tectonyx power
/// is `SharedSyncedTimer`, one unit to a player) is reset to the use frame
/// plus the reload, so the frames since the use are the reload less the
/// frames left; a timer never started, or ready, is past the action. A
/// dead one stops, so its death plays (`DYING`). It reads only saved
/// state (the player's timers).
fn act_out_powers(list: &mut ObjectList, ctx: &NewObjectContext<'_>, template: usize) {
    let now = ctx.frame;
    let units: Vec<usize> = list
        .registered
        .iter()
        .copied()
        .filter(|&i| {
            let o = &list.objects[i];
            o.template == template && o.status & OBJECT_STATUS_DESTROYED == 0
        })
        .collect();
    for i in units {
        let alive = !list.objects[i].effectively_dead;
        let player = crate::client::controlling_player(list, ctx, i);
        for (power, condition, frames) in ACTED_POWERS {
            let Some(reload) = ctx.special_powers.find(power).map(|p| p.reload_time) else {
                continue;
            };
            let ready = ctx
                .players
                .players
                .get(player)
                .and_then(|p| p.special_power_ready_frame(power));
            let acting = alive
                && ready.is_some_and(|ready| {
                    now < ready && reload.wrapping_sub(ready.wrapping_sub(now)) < frames
                });
            let bit = crate::art::condition_bit(condition);
            let o = &mut list.objects[i];
            if acting {
                o.module_conditions |= bit;
            } else {
                o.module_conditions &= !bit;
            }
        }
    }
}
