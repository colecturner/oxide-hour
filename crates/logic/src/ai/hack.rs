// `HackInternetAIUpdate.cpp`: a hacker unpacks, hacks cash on a timer and
// packs up before a command that came while it was hacking runs.
use crate::module::{AiCommand, AiStateId, CommandSource};
use crate::object::{NewObjectContext, ObjectList};
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_data::module::{HackInternetAiUpdateModuleData, ModuleData};
use std::io;

/// `DISABLED_HACKED`, the second entry of `DISABLED_NAMES`.
const DISABLED_HACKED: usize = 1;

/// `HackInternetAIUpdate`'s data, the module the state belongs to.
fn data<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
    module: usize,
) -> io::Result<&'a HackInternetAiUpdateModuleData> {
    match module_data(list, ctx, object, module) {
        Some(ModuleData::HackInternetAiUpdate(d)) => Ok(d),
        _ => Err(super::unsupported("a hacker's AI module data")),
    }
}

/// `getPackUnpackVariationFactor`.
fn variation_factor(
    ctx: &NewObjectContext<'_>,
    list: &ObjectList,
    object: usize,
    module: usize,
) -> f32 {
    data(list, ctx, object, module)
        .map(|d| d.pack_unpack_variation_factor)
        .unwrap_or(0.0)
}

/// A `Real` multiplied by a frame count, assigned to the original's
/// `UnsignedInt`: truncated.
fn frames(time: u32, variation: f32) -> u32 {
    (time as f32 * variation) as u32
}

/// `getUnpackTime`.
fn unpack_time(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize, module: usize) -> u32 {
    data(list, ctx, object, module).map_or(0, |d| d.unpack_time)
}

/// `getPackTime`: nothing to pack when leaving a building.
fn pack_time(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize, module: usize) -> u32 {
    if list.objects[object].contained_by.is_some() {
        return 0;
    }
    data(list, ctx, object, module).map_or(0, |d| d.pack_time)
}

/// `getCashUpdateDelay`, fast inside a building.
fn cash_update_delay(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> u32 {
    data(list, ctx, object, module).map_or(0, |d| {
        if list.objects[object].contained_by.is_some() {
            d.cash_update_delay_fast
        } else {
            d.cash_update_delay
        }
    })
}

/// `clearModelConditionFlags` and `setModelConditionState`.
fn clear_and_set(list: &mut ObjectList, object: usize, clear: u128, set: u128) {
    let o = &mut list.objects[object];
    o.module_conditions = (o.module_conditions & !clear) | set;
}

fn clear_condition(list: &mut ObjectList, object: usize, condition: u128) {
    list.objects[object].module_conditions &= !condition;
}

/// `addAudioEvent` of the hacker's per-unit sound `name` following it.
fn per_unit_sound(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize, name: &[u8]) {
    let thing = &ctx.things.templates[list.objects[object].template];
    let id = list.objects[object].id;
    list.fx_events.object_per_unit_sound(thing, name, id);
}

/// `UnpackingState::onEnter`: clear the other stances, be unpacking, then
/// draw the duration's variation.
pub(super) fn enter_unpacking(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let packing = crate::art::condition_bit("PACKING");
    let firing_a = crate::art::condition_bit("FIRING_A");
    let unpacking = crate::art::condition_bit("UNPACKING");
    clear_and_set(list, object, packing | firing_a | unpacking, unpacking);
    per_unit_sound(list, ctx, object, b"UnitUnpack");
    let factor = variation_factor(ctx, list, object, module);
    let variation = ctx.random.real_f32(1.0 - factor, 1.0 + factor);
    let frames_remaining = frames(unpack_time(list, ctx, object, module), variation);
    let machine = super::ai_mut(list, object, module)
        .machine
        .as_mut()
        .expect("a machine");
    machine.sleep_till = 0;
    machine.state = AiStateId::HackInternetUnpacking { frames_remaining };
    Ok(())
}

/// `UnpackingState::onExit`.
pub(super) fn exit_unpacking(list: &mut ObjectList, object: usize) {
    clear_condition(list, object, crate::art::condition_bit("UNPACKING"));
}

/// `PackingState::onEnter`: clear `FIRING_A`, be packing, then draw the
/// duration's variation (even when the pack time is zero because the
/// hacker is inside a building).
pub(super) fn enter_packing(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let firing_a = crate::art::condition_bit("FIRING_A");
    let packing = crate::art::condition_bit("PACKING");
    clear_and_set(list, object, firing_a, packing);
    per_unit_sound(list, ctx, object, b"UnitPack");
    let factor = variation_factor(ctx, list, object, module);
    let variation = ctx.random.real_f32(1.0 - factor, 1.0 + factor);
    let frames_remaining = frames(pack_time(list, ctx, object, module), variation);
    let machine = super::ai_mut(list, object, module)
        .machine
        .as_mut()
        .expect("a machine");
    machine.sleep_till = 0;
    machine.state = AiStateId::HackInternetPacking { frames_remaining };
    Ok(())
}

/// `PackingState::onExit`.
pub(super) fn exit_packing(list: &mut ObjectList, object: usize) {
    clear_condition(list, object, crate::art::condition_bit("PACKING"));
}

/// `HackInternetState::onEnter`: stop unpacking, be hacking, and set the
/// first cash delay.
fn enter_hack(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let unpacking = crate::art::condition_bit("UNPACKING");
    let firing_a = crate::art::condition_bit("FIRING_A");
    clear_and_set(list, object, unpacking, firing_a);
    let frames_remaining = cash_update_delay(list, ctx, object, module);
    let machine = super::ai_mut(list, object, module)
        .machine
        .as_mut()
        .expect("a machine");
    machine.sleep_till = 0;
    machine.state = AiStateId::HackInternet { frames_remaining };
    Ok(())
}

/// `HackInternetState::onExit`.
pub(super) fn exit_hack(list: &mut ObjectList, object: usize) {
    clear_condition(list, object, crate::art::condition_bit("FIRING_A"));
}

/// `isAllowedToRespondToAiCommands`: the dead, a computer's sleeping units
/// and a module that forbids player commands do not listen.
fn allowed(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    source: CommandSource,
) -> bool {
    if list.objects[object].effectively_dead {
        return false;
    }
    if super::moving::is_computer_controlled(list, ctx, object)
        && super::ai(list, object, module).attitude == super::AI_SLEEP
    {
        return false;
    }
    !(source == CommandSource::Player
        && module_data(list, ctx, object, module)
            .and_then(ModuleData::ai_update)
            .is_some_and(|data| data.forbid_player_commands))
}

/// `HackInternetAIUpdate::aiDoCommand`, and the `AICMD_HACK_INTERNET` arm
/// of `AIUpdateInterface::aiDoCommand` behind it: a command while hacking
/// or packing is kept for after the pack; a command while hacking starts
/// the pack at once.
fn store_pending(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    command: AiCommand,
    source: CommandSource,
) -> io::Result<()> {
    let hacking = matches!(
        super::ai(list, object, module)
            .machine
            .as_ref()
            .map(|m| &m.state),
        Some(AiStateId::HackInternet { .. })
    );
    super::ai_mut(list, object, module).hack_pending = Some((command, source));
    if hacking {
        super::moving::exit_state_to_clear(list, ctx, object, module)?;
        super::ai_mut(list, object, module).last_command_source = CommandSource::Ai;
        enter_packing(list, ctx, object, module)?;
    }
    Ok(())
}

/// `HackInternetAIUpdate::aiDoCommand`'s pending branch, for a command
/// that arrives through another AI entry point. Returns whether it took
/// the command. The caller has already asked
/// `isAllowedToRespondToAiCommands`.
pub(crate) fn intercept_pending(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    command: AiCommand,
    source: CommandSource,
) -> io::Result<bool> {
    match super::ai(list, object, module)
        .machine
        .as_ref()
        .map(|m| &m.state)
    {
        Some(AiStateId::HackInternet { .. }) | Some(AiStateId::HackInternetPacking { .. }) => {
            store_pending(list, ctx, object, module, command, source)?;
            Ok(true)
        }
        _ => {
            // `HackInternetAIUpdate::aiDoCommand`: a command that reaches
            // the base dispatch clears any pending command first.
            super::ai_mut(list, object, module).hack_pending = None;
            Ok(false)
        }
    }
}

/// `AIUpdateInterface::privateHackInternet`: clear the machine, keep the
/// source, and enter `UNPACKING`; or, from the pending branch, keep the
/// command for after the pack.
pub(crate) fn ai_hack_internet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    source: CommandSource,
) -> io::Result<()> {
    if !allowed(list, ctx, object, module, source) {
        return Ok(());
    }
    if intercept_pending(list, ctx, object, module, AiCommand::HackInternet, source)? {
        return Ok(());
    }
    super::moving::clear_for_command(list, ctx, object, module, source)?;
    // `privateHackInternet` clears, then `findUpdateModule` looks for a
    // `HackInternetAIUpdate`; one without it is left idle (the original's
    // `DEBUG_CRASH`). The one-dollar fallback is only for a hacker whose
    // cash entries are all zero.
    if data(list, ctx, object, module).is_err() {
        return Ok(());
    }
    enter_unpacking(list, ctx, object, module)
}

/// `HackInternetState::update`'s payout: the veterancy's amount, falling
/// through a missing (zero) entry to a lower one, and one dollar if none.
fn cash_amount(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let d = data(list, ctx, object, module)?;
    let amounts = [
        d.regular_cash_amount,
        d.veteran_cash_amount,
        d.elite_cash_amount,
        d.heroic_cash_amount,
    ];
    let level = list.objects[object].veterancy_level.min(3);
    for amount in amounts[..=level].iter().rev() {
        if *amount != 0 {
            return Ok(*amount);
        }
    }
    Ok(1)
}

/// A copy of the state's timer, for the update that mutates the machine.
#[derive(Clone, Copy)]
enum HackTimer {
    Unpacking(u32),
    Hacking(u32),
    Packing(u32),
    Other,
}

fn timer(list: &ObjectList, object: usize, module: usize) -> HackTimer {
    match super::ai(list, object, module)
        .machine
        .as_ref()
        .map(|m| &m.state)
    {
        Some(AiStateId::HackInternetUnpacking { frames_remaining }) => {
            HackTimer::Unpacking(*frames_remaining)
        }
        Some(AiStateId::HackInternet { frames_remaining }) => HackTimer::Hacking(*frames_remaining),
        Some(AiStateId::HackInternetPacking { frames_remaining }) => {
            HackTimer::Packing(*frames_remaining)
        }
        _ => HackTimer::Other,
    }
}

/// Set the current state's timer, if it is still that state.
fn set_timer(list: &mut ObjectList, object: usize, module: usize, value: HackTimer) {
    let Some(machine) = super::ai_mut(list, object, module).machine.as_mut() else {
        return;
    };
    machine.state = match (value, &machine.state) {
        (HackTimer::Unpacking(frames), AiStateId::HackInternetUnpacking { .. }) => {
            AiStateId::HackInternetUnpacking {
                frames_remaining: frames,
            }
        }
        (HackTimer::Hacking(frames), AiStateId::HackInternet { .. }) => AiStateId::HackInternet {
            frames_remaining: frames,
        },
        (HackTimer::Packing(frames), AiStateId::HackInternetPacking { .. }) => {
            AiStateId::HackInternetPacking {
                frames_remaining: frames,
            }
        }
        _ => return,
    };
}

/// The state's update. `CONTINUE` keeps its state; a finished unpack or
/// pack moves to the next, as `StateMachine::internalSetState` does.
pub(super) fn update_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    match timer(list, object, module) {
        HackTimer::Unpacking(frames_remaining) => {
            // The flag is set again every frame: a special ability's
            // cleanup may have cleared it after the state's `onEnter`.
            list.objects[object].module_conditions |= crate::art::condition_bit("UNPACKING");
            if frames_remaining > 0 {
                set_timer(
                    list,
                    object,
                    module,
                    HackTimer::Unpacking(frames_remaining - 1),
                );
                Ok(())
            } else {
                exit_unpacking(list, object);
                enter_hack(list, ctx, object, module)
            }
        }
        HackTimer::Hacking(frames_remaining) => {
            if list.objects[object].disabled_mask & (1 << DISABLED_HACKED) != 0 {
                // Don't hack while hacked, hehe.
                return Ok(());
            }
            if frames_remaining > 0 {
                set_timer(
                    list,
                    object,
                    module,
                    HackTimer::Hacking(frames_remaining - 1),
                );
                return Ok(());
            }
            let amount = cash_amount(list, ctx, object, module)?;
            let xp = data(list, ctx, object, module)?.xp_per_cash_update;
            let player = controlling_player(list, ctx, object);
            let account = &mut ctx.players.players[player];
            account.money = account.money.wrapping_add(amount);
            account.money_earned = account.money_earned.wrapping_add(amount as i32);
            crate::object::add_experience_points(list, object, xp as i32, ctx)?;
            // The cash floating 20 over the hacker, green; over an
            // internet center somewhere over its middle.
            let container = list.objects[object].contained_by;
            let only_for = crate::dock::hidden_cash(list, ctx, object)
                .or_else(|| container.and_then(|c| crate::dock::hidden_cash(list, ctx, c)));
            let [x, y, z] = list.objects[object].position;
            let jitter = container.map_or([0.0; 2], |c| {
                let g = &list.objects[c].geometry;
                [g.major_radius * 0.3, g.minor_radius * 0.3]
            });
            list.fx_events
                .push(crate::fx_events::FxEvent::FloatingCash {
                    amount: amount as i32,
                    position: [x, y, z + 20.0],
                    color: 0xff00_ff00,
                    only_for,
                    jitter,
                });
            per_unit_sound(list, ctx, object, b"UnitCashPing");
            // Reset the timer and start a new cycle.
            let delay = cash_update_delay(list, ctx, object, module);
            set_timer(list, object, module, HackTimer::Hacking(delay));
            Ok(())
        }
        HackTimer::Packing(frames_remaining) => {
            if frames_remaining > 0 {
                set_timer(
                    list,
                    object,
                    module,
                    HackTimer::Packing(frames_remaining - 1),
                );
                Ok(())
            } else {
                exit_packing(list, object);
                super::moving::enter_idle(list, ctx, object, module);
                Ok(())
            }
        }
        HackTimer::Other => Ok(()),
    }
}

/// `HackInternetAIUpdate::update`: once the base machine is idle again, a
/// command kept while hacking runs; then the base update. It never sleeps.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    if super::ai(list, object, module).is_idle_base() {
        if let Some((command, source)) = super::ai_mut(list, object, module).hack_pending.take() {
            if allowed(list, ctx, object, module, source) {
                super::jet::do_command(list, ctx, object, module, command, source)?;
            }
        }
    }
    super::update(list, ctx, object, module)?;
    Ok(UPDATE_SLEEP_NONE)
}
