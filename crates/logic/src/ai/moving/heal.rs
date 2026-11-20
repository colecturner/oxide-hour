// Based on EA's AIUpdate.cpp, AIStates.cpp, StateMachine.cpp,
// AIPathfind.cpp and Locomotor.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `aiGetHealed`: going to a place that heals (AIUpdate.cpp,
//! ActionManager.cpp).

use super::*;

/// `aiGetHealed` through `aiDoCommand` as an idle unit's mood is checked:
/// `privateGetHealed`, whose checks the caller made, goes on to
/// `aiEnter`, `privateEnter`, which an immobile or disabled object
/// ignores and a unit that may enter obeys: its machine clears, the goal
/// object is set, the command's source kept, and it enters `AI_ENTER`.
/// `AIEnterState::onEnter`: not if it may not (with the capacity now
/// checked), which is not ported; the pathfinder ignores the goal, and
/// the locomotor may stand where it may not otherwise, heading for the
/// goal's position without adjusting it.
pub(crate) fn ai_get_healed(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    heal_pad: usize,
    source: CommandSource,
) -> io::Result<()> {
    // `AssaultTransportAIUpdate::aiDoCommand` forgets its members for a
    // command from outside the AI before the base dispatch.
    reset_assault_transport_for_command(list, object, module, source);
    let o = &list.objects[object];
    if o.effectively_dead {
        return Ok(());
    }
    if is_computer_controlled(list, ctx, object) && ai(list, object, module).attitude == AI_SLEEP {
        return Ok(());
    }
    if railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(());
    }
    let thing = &ctx.things.templates[o.template];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    if !MOVING_AI_MODULES.contains(&thing.behavior_modules[i].name.as_slice())
        && thing.behavior_modules[i].name.as_slice() != b"AssaultTransportAIUpdate"
    {
        return Err(unsupported(&format!(
            "a unit with {} entering a heal pad is not ported",
            String::from_utf8_lossy(&thing.behavior_modules[i].name)
        )));
    }
    private_enter(list, ctx, object, module, heal_pad, source)
}

/// `ActionManager::canGetHealedAt`
/// (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/Common/RTS/ActionManager.cpp:331-379`),
/// in the original's order: an ally's heal pad, alive, neither side under
/// construction, the pad not sold; only infantry; the pad not fogged or
/// worse for a human's unit unless a script asks
/// (`isObjectShroudedForAction`, `:100-126`); and health to gain.
pub(crate) fn can_get_healed_at(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    heal_dest: usize,
    source: CommandSource,
) -> bool {
    /// `OBJECT_STATUS_UNDER_CONSTRUCTION` and `OBJECT_STATUS_SOLD`.
    const UNDER_CONSTRUCTION: u128 = crate::object::OBJECT_STATUS_UNDER_CONSTRUCTION;
    const SOLD: u128 = 1 << 19;
    if relationship(list, ctx, object, heal_dest) != Relationship::Allies {
        return false;
    }
    let (o, dest) = (&list.objects[object], &list.objects[heal_dest]);
    if dest.effectively_dead {
        return false;
    }
    if o.status & UNDER_CONSTRUCTION != 0 || dest.status & UNDER_CONSTRUCTION != 0 {
        return false;
    }
    if dest.status & SOLD != 0 {
        return false;
    }
    if !kind_of!(&ctx.things.templates[o.template], "INFANTRY") {
        return false;
    }
    if !kind_of!(&ctx.things.templates[dest.template], "HEAL_PAD") {
        return false;
    }
    if ctx.players.players[controlling_player(list, ctx, object)].player_type == PlayerType::Human
        && source != CommandSource::Script
        && crate::partition::is_fogged_for(list, ctx, object, heal_dest)
    {
        return false;
    }
    // "No point in healing if you have full health": only a body can say.
    if o.body.is_some() && crate::body::health(o) == crate::body::max_health(o) {
        return false;
    }
    true
}

/// `AIUpdateInterface::aiGetHealed` (`AICMD_GET_HEALED` through
/// `aiDoCommand`) for a command from outside the idle heal search:
/// `isAllowedToRespondToAiCommands` (the dead, a unit that takes no more
/// commands, a computer's sleeping units and a player's command to a unit
/// that forbids them do not listen), the railed transport's player filter,
/// each subclass's `aiDoCommand` (a jet or a Chinook may keep the order for
/// later, a dozer's player command cancels its task), then
/// `privateGetHealed`.
pub fn ai_get_healed_at(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    heal_dest: ObjectId,
    source: CommandSource,
) -> io::Result<()> {
    if !crate::ai::face::allowed_to_respond(list, ctx, object, module, source) {
        return Ok(());
    }
    if railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(());
    }
    let command = AiCommand::GetHealed(heal_dest);
    if intercept_command(list, ctx, object, module, command, source)? {
        return Ok(());
    }
    private_get_healed(list, ctx, object, module, heal_dest, source)
}

/// `AIUpdateInterface::privateGetHealed`
/// (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/Object/Update/AIUpdate.cpp:2741-2742,
/// 3735-3745`): where `canGetHealedAt` allows it, the unit enters the heal
/// pad through `aiEnter`, a command of its own.
pub(in crate::ai) fn private_get_healed(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    heal_dest: ObjectId,
    source: CommandSource,
) -> io::Result<()> {
    let Some(heal_dest) = list.find(heal_dest) else {
        return Ok(());
    };
    if !can_get_healed_at(list, ctx, object, heal_dest, source) {
        return Ok(());
    }
    ai_enter(list, ctx, object, module, heal_dest, source)
}
