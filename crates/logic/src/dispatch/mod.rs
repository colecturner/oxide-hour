//! `GameLogic::logicMessageDispatcher` (`GameLogicDispatch.cpp:352-2014`):
//! the per-message prologue and epilogue and the routing of each message
//! type to its handler module.
//!
//! Skeleton contract for the wave-058 workers (do not change the signatures
//! without the supervisor):
//! - [`process_command_list`] is what the frame loop calls at retail's
//!   `processCommandList` point.
//! - Each submodule exposes `handle(list, ctx, msg: &Message, group:
//!   &mut Option<u32>) -> io::Result<bool>`, returning `Ok(true)` when it
//!   consumed the message type. `group` is the transient prologue
//!   `AIGroup` id in `list.ai_groups` (`None` when retail's pointer is
//!   NULL); a handler that must leak it (retail returns before the
//!   epilogue) sets it to `None` after deciding not to destroy it.

use std::io;

use crate::command_list::{CommandList, GameMessage};
use crate::object::{NewObjectContext, ObjectList};

pub mod economy;
pub mod misc;
pub mod orders;
pub mod selection;

/// A message being dispatched. The issuing player is the `PlayerList`
/// index `msg.player`.
pub type Message = GameMessage;

/// `GameLogic::processCommandList`: dispatch every message in FIFO order.
pub fn process_command_list(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    commands: &CommandList,
) -> io::Result<()> {
    for msg in commands.iter() {
        dispatch(list, ctx, msg)?;
    }
    Ok(())
}

/// [`process_command_list`] in a network game: `MSG_LOGIC_CRC` takes the
/// `TheNetwork` branch ([`misc::handle_network_crc_message`]; its prologue
/// and epilogue do nothing for that type), and the cached CRCs are
/// compared after the list (`GameLogic::processCommandList`,
/// `GameLogic.cpp:2540-2605`).
pub fn process_network_command_list(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    commands: &CommandList,
    net: &mut misc::NetworkCrc,
) -> io::Result<()> {
    net.begin_command_list();
    for msg in commands.iter() {
        if msg.kind == crate::command_list::MSG_LOGIC_CRC {
            misc::handle_network_crc_message(ctx, net, msg)?;
        } else {
            dispatch(list, ctx, msg)?;
        }
    }
    net.validate(ctx.frame);
    Ok(())
}

/// `MSG_NEW_GAME` and `MSG_EXECUTE_RAILED_TRANSPORT`: the release
/// dispatcher's cases the port does not have.
const UNPORTED_CASES: [i32; 2] = [crate::command_list::MSG_NEW_GAME, 1055];

/// `logicMessageDispatcher` for one message.
pub fn dispatch(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    msg: &Message,
) -> io::Result<()> {
    // Not in retail: the port's secret unit, outside the dispatcher's
    // prologue and epilogue, so a summon touches no selection group.
    if msg.kind == crate::kaiju::MSG_IRONDUNES_SUMMON_KAIJU {
        return crate::kaiju::dispatch_summon(list, ctx, msg);
    }
    let mut group = selection::prologue(list, ctx, msg)?;
    let handled = selection::handle(list, ctx, msg, &mut group)?
        || orders::handle(list, ctx, msg, &mut group)?
        || economy::handle(list, ctx, msg, &mut group)?
        || misc::handle(list, ctx, msg, &mut group)?;
    // The switch has no default: a type it has no case for (a debug type
    // the release build leaves out, `MSG_DO_SURRENDER` without
    // `ALLOW_SURRENDER`, a hack type only the client converts) passes
    // through the prologue and epilogue and does nothing. Only the cases
    // retail has and the port lacks stop: `MSG_NEW_GAME`, which the
    // client sends to its own logic and never travels in a network or
    // replay command list, and `MSG_EXECUTE_RAILED_TRANSPORT`, whose
    // `privateExecuteRailedTransport` asks the RailedTransportDock, which
    // is not kept. (The meta path build markers are client-local too,
    // "never sent over the network"; their case only sets the
    // dispatcher's static build plan flag.)
    if !handled && UNPORTED_CASES.contains(&msg.kind) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("game message type {} is not ported", msg.kind),
        ));
    }
    selection::epilogue(list, msg, group);
    Ok(())
}
