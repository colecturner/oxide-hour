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

/// `logicMessageDispatcher` for one message.
pub fn dispatch(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    msg: &Message,
) -> io::Result<()> {
    let mut group = selection::prologue(list, ctx, msg)?;
    let handled = selection::handle(list, ctx, msg, &mut group)?
        || orders::handle(list, ctx, msg, &mut group)?
        || economy::handle(list, ctx, msg, &mut group)?
        || misc::handle(list, ctx, msg, &mut group)?;
    if !handled {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("game message type {} is not ported", msg.kind),
        ));
    }
    selection::epilogue(list, msg, group);
    Ok(())
}
