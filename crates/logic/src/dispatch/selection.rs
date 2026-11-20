//! Selection, hotkey squads and the dispatcher prologue/epilogue: see
//! `dispatch/mod.rs` for the contract.
//!
//! Retail keeps one `Squad` for `Player::m_currentSelection` and ten for
//! `Player::m_squads` (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/
//! Include/Common/Player.h:113,823-824`). The port keeps them per player on
//! [`ObjectList::selections`] so the dispatcher owns both the state and its
//! reset; a new game's fresh [`ObjectList`] therefore starts empty, as
//! `Player::init` recreates every squad
//! (`reference/.../Common/RTS/Player.cpp:407-418`).
//!
//! `Squad` is the ordered ID list of `Squad.cpp:58-123`; every handler here
//! preserves retail's evaluation order, including the raw `GameMessageArgument`
//! union reads the corpus needs: arguments are read as `ObjectID` regardless of
//! their recorded type, so a `Boolean(false)` found where an ID is expected
//! reads as `INVALID_ID` and is skipped.

use std::io;

use super::Message;
use crate::command_list::{
    MessageArgument, MSG_BEGIN_NETWORK_MESSAGES, MSG_END_NETWORK_MESSAGES, MSG_LOGIC_CRC,
    MSG_SET_REPLAY_CAMERA,
};
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectId, ObjectList};
use crate::player::{GameMode, MAX_PLAYER_COUNT};
use crate::upgrade::controlling_player;

/// `NUM_HOTKEY_SQUADS`.
pub const NUM_HOTKEY_SQUADS: usize = 10;

/// `MSG_CREATE_SELECTED_GROUP`.
pub const MSG_CREATE_SELECTED_GROUP: i32 = 1001;
/// `MSG_CREATE_SELECTED_GROUP_NO_SOUND`.
pub const MSG_CREATE_SELECTED_GROUP_NO_SOUND: i32 = 1002;
/// `MSG_DESTROY_SELECTED_GROUP`.
pub const MSG_DESTROY_SELECTED_GROUP: i32 = 1003;
/// `MSG_REMOVE_FROM_SELECTED_GROUP`.
pub const MSG_REMOVE_FROM_SELECTED_GROUP: i32 = 1004;
/// `MSG_SELECTED_GROUP_COMMAND`: an empty case in the switch.
pub const MSG_SELECTED_GROUP_COMMAND: i32 = 1005;
/// `MSG_CREATE_TEAM0`, whose nine siblings follow it.
pub const MSG_CREATE_TEAM0: i32 = 1006;
/// `MSG_SELECT_TEAM0`, whose nine siblings follow it.
pub const MSG_SELECT_TEAM0: i32 = 1016;
/// `MSG_ADD_TEAM0`, whose nine siblings follow it.
pub const MSG_ADD_TEAM0: i32 = 1026;
/// `MSG_AREA_SELECTION`: retail has no case for it, so only the prologue
/// and epilogue act.
pub const MSG_AREA_SELECTION: i32 = 1058;

/// `Squad`: an ordered `ObjectID` list with no de-duplication
/// (`reference/.../GameLogic/AI/Squad.cpp:58-88`). The cache of live objects
/// is rebuilt on demand; only the ID list is persistent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Squad {
    ids: Vec<ObjectId>,
}

impl Squad {
    pub fn new() -> Self {
        Self::default()
    }

    /// `m_objectIDs`, in insertion order.
    pub fn ids(&self) -> &[ObjectId] {
        &self.ids
    }

    /// `Squad::getSizeOfGroup`.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// `Squad::clearSquad`.
    pub fn clear(&mut self) {
        self.ids.clear();
    }

    /// `Squad::addObject`: a null object adds nothing.
    pub fn add_object(&mut self, list: &ObjectList, object: usize) {
        if let Some(o) = list.objects.get(object) {
            self.ids.push(o.id);
        }
    }

    /// `Squad::addObjectID`.
    pub fn add_object_id(&mut self, id: ObjectId) {
        self.ids.push(id);
    }

    /// `Squad::removeObject`: erase the first occurrence only.
    pub fn remove_object(&mut self, list: &ObjectList, object: usize) {
        if let Some(o) = list.objects.get(object) {
            self.remove_object_id(o.id);
        }
    }

    /// `Squad::removeObject` by id.
    pub fn remove_object_id(&mut self, id: ObjectId) {
        if let Some(at) = self.ids.iter().position(|&candidate| candidate == id) {
            self.ids.remove(at);
        }
    }

    /// `Squad::isOnSquad`.
    pub fn is_on_squad(&self, id: ObjectId) -> bool {
        self.ids.contains(&id)
    }

    /// `Squad::getAllObjects`: drop IDs whose object is gone, in list order.
    pub fn get_all_objects(&mut self, list: &ObjectList) -> Vec<usize> {
        let mut cached = Vec::with_capacity(self.ids.len());
        let mut kept = Vec::with_capacity(self.ids.len());
        for &id in &self.ids {
            if let Some(object) = list.find(id) {
                kept.push(id);
                cached.push(object);
            }
        }
        self.ids = kept;
        cached
    }

    /// `Squad::getLiveObjects`: prune dead IDs, then keep only objects for
    /// which `Object::isSelectable` is true (`Squad.cpp:108-123`).
    pub fn get_live_objects(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
    ) -> Vec<usize> {
        self.get_all_objects(list)
            .into_iter()
            .filter(|&object| is_selectable(list, ctx, object))
            .collect()
    }

    fn set_ids(&mut self, ids: Vec<ObjectId>) {
        self.ids = ids;
    }
}

/// One player's `m_currentSelection` and `m_squads[NUM_HOTKEY_SQUADS]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerSelection {
    current: Squad,
    hotkeys: [Squad; NUM_HOTKEY_SQUADS],
}

impl Default for PlayerSelection {
    fn default() -> Self {
        Self {
            current: Squad::new(),
            hotkeys: std::array::from_fn(|_| Squad::new()),
        }
    }
}

/// One `selectObject` reaching its `affectClient` branch: the player, the
/// object, and whether it starts a new selection (`deselectAllDrawables`
/// first). With `deselect`, a `deselectObject(..., affectClient = TRUE)`
/// instead: `TheInGameUI->deselectDrawable`, whatever the local player
/// (`player` is the first player in the mask).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientSelect {
    pub player: usize,
    pub id: ObjectId,
    pub new_selection: bool,
    pub deselect: bool,
}

/// Every player's selection state, indexed by `PlayerList` index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selections {
    players: Vec<PlayerSelection>,
    /// When a client asks for it, every `selectObject` as its
    /// `affectClient` branch would see it, in order, for a client that
    /// mirrors the recorded selections on screen. Client state only: no
    /// CRC or save holds it.
    pub client_log: Option<Vec<ClientSelect>>,
}

impl Default for Selections {
    fn default() -> Self {
        Self::new()
    }
}

impl Selections {
    pub fn new() -> Self {
        Self {
            players: (0..MAX_PLAYER_COUNT)
                .map(|_| PlayerSelection::default())
                .collect(),
            client_log: None,
        }
    }

    /// `Player::init`'s per-game squad reset (a client's log stays).
    pub fn reset(&mut self) {
        let log = self.client_log.take();
        *self = Self::new();
        self.client_log = log;
    }

    /// A player's `m_currentSelection`; always present for a valid index.
    pub fn current(&self, player: usize) -> Option<&Squad> {
        self.players.get(player).map(|selection| &selection.current)
    }

    pub fn current_mut(&mut self, player: usize) -> Option<&mut Squad> {
        self.players
            .get_mut(player)
            .map(|selection| &mut selection.current)
    }

    /// A player's hotkey squad `hotkey` (`0..NUM_HOTKEY_SQUADS`).
    pub fn hotkey(&self, player: usize, hotkey: usize) -> Option<&Squad> {
        self.players
            .get(player)
            .and_then(|selection| selection.hotkeys.get(hotkey))
    }

    pub fn hotkey_mut(&mut self, player: usize, hotkey: usize) -> Option<&mut Squad> {
        self.players
            .get_mut(player)
            .and_then(|selection| selection.hotkeys.get_mut(hotkey))
    }
}

impl ObjectList {
    /// Clear every player's current selection and hotkey squads. A new game
    /// builds a fresh [`ObjectList`]; this is the equivalent when one is
    /// reused.
    pub fn reset_selections(&mut self) {
        self.selections.reset();
    }
}

/// `Object::isSelectable`: `ALWAYS_SELECTABLE`, or a `SELECTABLE` object that
/// is neither `UNSELECTABLE` nor effectively dead
/// (`reference/.../GameLogic/Object/Object.cpp:3025-3046`).
pub fn is_selectable(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let o = &list.objects[object];
    if kind_of!(&ctx.things.templates[o.template], "ALWAYS_SELECTABLE") {
        return true;
    }
    o.is_selectable && o.status & status_bit!("UNSELECTABLE") == 0 && !o.effectively_dead
}

/// `Object::isMassSelectable`: selectable and not a structure
/// (`reference/.../Object.cpp:3048-3051`).
fn is_mass_selectable(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    is_selectable(list, ctx, object)
        && !kind_of!(
            &ctx.things.templates[list.objects[object].template],
            "STRUCTURE"
        )
}

/// `AIGroup::add`'s validity test: an object with an AI, a structure, or one
/// that is always selectable (`reference/.../GameLogic/AI/AIGroup.cpp:170-204`).
/// This mirrors [`crate::ai::group::AiGroups::add_object`], which cannot be
/// called while the selections borrow is live; keep the two in step.
fn group_accepts_object(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let o = &list.objects[object];
    let has_ai = o
        .modules
        .iter()
        .rposition(|module| matches!(module.state, ModuleState::Ai(_)))
        .is_some();
    has_ai
        || kind_of!(&ctx.things.templates[o.template], "STRUCTURE")
        || kind_of!(&ctx.things.templates[o.template], "ALWAYS_SELECTABLE")
}

/// `AIGroup::add` after its validity test: push and maintain the group's
/// membership. [`crate::ai::group::AiGroups::add_member`] is the primitive.
fn add_to_group(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    group: u32,
    object: usize,
) -> bool {
    if !group_accepts_object(list, ctx, object) {
        return false;
    }
    let id = list.objects[object].id;
    list.ai_groups.add_member(group, id)
}

/// `Player::getCurrentSelectionAsAIGroup` → `Squad::aiGroupFromSquad`
/// (`reference/.../Common/RTS/Player.cpp:3741-3747`,
/// `Squad.cpp:182-195`): prune the selection, filter it by
/// `Object::isSelectable`, and `AIGroup::add` each survivor in order.
fn fill_group_from_current_selection(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    group: u32,
) {
    let ids = match list.selections.current(player) {
        Some(squad) => squad.ids().to_vec(),
        None => return,
    };
    let mut kept = Vec::with_capacity(ids.len());
    let mut live = Vec::new();
    for id in ids {
        if let Some(object) = list.find(id) {
            kept.push(id);
            if is_selectable(list, ctx, object) {
                live.push(object);
            }
        }
    }
    if let Some(squad) = list.selections.current_mut(player) {
        squad.set_ids(kept);
    }
    for object in live {
        add_to_group(list, ctx, group, object);
    }
}

/// `Player::setCurrentlySelectedAIGroup`
/// (`reference/.../Player.cpp:3750-3762`): clear, then copy the group's IDs.
fn set_current_selection_from_group(list: &mut ObjectList, player: usize, group: u32) {
    let ids = list
        .ai_groups
        .group(group)
        .map(|group| group.members().to_vec())
        .unwrap_or_default();
    if let Some(squad) = list.selections.current_mut(player) {
        squad.clear();
        squad.set_ids(ids);
    }
}

/// `Player::setCurrentlySelectedAIGroup(NULL)`.
fn clear_current_selection(list: &mut ObjectList, player: usize) {
    if let Some(squad) = list.selections.current_mut(player) {
        squad.clear();
    }
}

/// `Player::addAIGroupToCurrentSelection`
/// (`reference/.../Player.cpp:3805-3823`): append every ID, no de-duplication.
fn add_group_to_current_selection(list: &mut ObjectList, player: usize, group: u32) {
    let ids = list
        .ai_groups
        .group(group)
        .map(|group| group.members().to_vec())
        .unwrap_or_default();
    if let Some(squad) = list.selections.current_mut(player) {
        for id in ids {
            squad.add_object_id(id);
        }
    }
}

/// `GameLogic::selectObject` (`reference/.../GameLogic/System/GameLogic.cpp:
/// 2619-2668`). `playerMask` is always one player here (`getPlayerMask`
/// `1 << playerIndex`), so the mask loop is this single iteration.
pub(crate) fn select_object(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    create_new_selection: bool,
    player: usize,
) {
    if !is_mass_selectable(list, ctx, object) && !create_new_selection {
        return;
    }
    let group = list.ai_groups.create_group();
    add_to_group(list, ctx, group, object);
    if create_new_selection {
        set_current_selection_from_group(list, player, group);
    } else {
        add_group_to_current_selection(list, player, group);
    }
    list.ai_groups.destroy_group(group);
    let id = list.objects[object].id;
    if let Some(log) = list.selections.client_log.as_mut() {
        log.push(ClientSelect {
            player,
            id,
            new_selection: create_new_selection,
            deselect: false,
        });
    }
}

/// The command-centre selection `GameLogic::startNewGame` makes for a
/// multiplayer or skirmish game (`reference/ea-GameLogic.cpp:2289-2305`).
/// The caller runs it only when `TheRecorder->isMultiplayer()` is true; in a
/// replay that is any occupied recorded slot (`Recorder.cpp:1589-1600`).
///
/// Players are visited in index order (`for (Int i = 0; i < MAX_PLAYER_COUNT;
/// ++i)`), and a player that is an observer or dead is skipped
/// (`Player::isPlayerActive`, `Player.cpp:3955-3959`). Each active player's
/// objects are walked through `Player::iterateObjects` (`Player.cpp:1798-1805`)
/// -- the player's team prototypes in list order, each prototype's team
/// instances newest first, each team's members newest first -- and
/// `findAndSelectCommandCenter` (`GameLogic.cpp:2373-2381`) selects the first
/// object that is `KINDOF_COMMANDCENTER`. That is one temporary `AIGroup` per
/// player with a command centre (`selectObject`, `GameLogic.cpp:2619-2666`),
/// created and destroyed immediately, so the group ids are consumed in player
/// order (retail's first four are ids 1-4). `selectObject` selects for the
/// object's controlling player (`obj->getControllingPlayer()->getPlayerMask()`),
/// not necessarily the player being iterated; `affectClient` only refreshes
/// the client's drawable selection and has no logic effect.
pub fn select_command_centers_at_start(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
) -> io::Result<()> {
    for player in 0..MAX_PLAYER_COUNT {
        let p = &ctx.players.players[player];
        if p.observer || p.is_player_dead {
            continue;
        }
        let mut command_center = None;
        'objects: for &prototype in &p.team_prototypes {
            let prototype = &ctx.teams.prototypes[prototype];
            for &team in &prototype.instances {
                for &member in &ctx.teams.teams[team].members {
                    let template = list.objects[member].template;
                    if kind_of!(&ctx.things.templates[template], "COMMANDCENTER") {
                        command_center = Some(member);
                        break 'objects;
                    }
                }
            }
        }
        if let Some(object) = command_center {
            let controlling = controlling_player(list, ctx, object);
            select_object(list, ctx, object, true, controlling);
        }
    }
    Ok(())
}

/// `GameLogic::deselectObject` (`reference/.../GameLogic.cpp:2670-2710`):
/// snapshot the selection into a temporary group, `remove` the object, then
/// replace the selection with the (possibly pruned) group or clear it when
/// the removal emptied and destroyed the group.
fn deselect_object(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    player: usize,
) {
    let group = list.ai_groups.create_group();
    fill_group_from_current_selection(list, ctx, player, group);
    let id = list.objects[object].id;
    let last_member = list
        .ai_groups
        .group(group)
        .is_some_and(|group| group.members().len() == 1 && group.members()[0] == id);
    let removed = list.ai_groups.remove_member(group, id);
    let destroyed = removed && last_member;
    if !destroyed {
        set_current_selection_from_group(list, player, group);
        list.ai_groups.destroy_group(group);
    } else {
        clear_current_selection(list, player);
    }
}

/// `GameLogic::deselectObject` with `PLAYERMASK_ALL`: every player slot in
/// the mask gets its own temporary group, including empty or inactive ones
/// (`reference/ea-GameLogic.cpp:2670-2726`). Selling a structure reaches it
/// from `BuildAssistant::sellObject` (`reference/ea-BuildAssistant.cpp:
/// 1549`), and filling each group moves the player's selected objects out
/// of their persistent AI groups.
pub(crate) fn deselect_object_from_all_players(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) {
    for player in 0..MAX_PLAYER_COUNT {
        deselect_object(list, ctx, object, player);
    }
    log_client_deselect(list, object, 0);
}

/// `deselectObject`'s `affectClient` branch: the drawable leaves
/// `TheInGameUI`'s selection (client state only).
fn log_client_deselect(list: &mut ObjectList, object: usize, player: usize) {
    let id = list.objects[object].id;
    if let Some(log) = list.selections.client_log.as_mut() {
        log.push(ClientSelect {
            player,
            id,
            new_selection: false,
            deselect: true,
        });
    }
}

/// `GameLogic::deselectObject` with `~controllingPlayer->getPlayerMask()`:
/// every player slot except the controlling one (`reference/ea-Object.cpp:
/// 3447`, `Object::maskObject`). Masking is the only caller; the owning
/// player may keep the object selected.
pub(crate) fn deselect_object_from_all_players_except(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    controlling_player: usize,
) {
    for player in 0..MAX_PLAYER_COUNT {
        if player != controlling_player {
            deselect_object(list, ctx, object, player);
        }
    }
    if let Some(first) = (0..MAX_PLAYER_COUNT).find(|&p| p != controlling_player) {
        log_client_deselect(list, object, first);
    }
}

/// `AIGroup::removeAnyObjectsNotOwnedByPlayer`
/// (`reference/.../AIGroup.cpp:259-286`): TRUE only when a removal emptied
/// and destroyed the group.
fn remove_any_objects_not_owned_by_player(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    group: u32,
    owner: usize,
) -> bool {
    let members = match list.ai_groups.group(group) {
        Some(group) => group.members().to_vec(),
        None => return false,
    };
    for id in members {
        // Retail skips a null member without advancing its iterator (an
        // infinite loop); the port advances. A member ID with no live object
        // cannot be owned by anyone either way.
        let Some(object) = list.find(id) else {
            continue;
        };
        if controlling_player(list, ctx, object) == owner {
            continue;
        }
        let last_member = list
            .ai_groups
            .group(group)
            .is_some_and(|group| group.members().len() == 1 && group.members()[0] == id);
        let removed = list.ai_groups.remove_member(group, id);
        if removed && last_member {
            return true;
        }
    }
    false
}

/// `Player::processCreateTeamGameMessage`
/// (`reference/.../Player.cpp:3661-3684`): clear the hotkey squad, then for
/// each found object remove it from every hotkey squad and append it.
fn process_create_team(list: &mut ObjectList, player: usize, hotkey: usize, msg: &Message) {
    if let Some(squad) = list.selections.hotkey_mut(player, hotkey) {
        squad.clear();
    }
    for argument in &msg.arguments {
        let id = argument_object_id(argument);
        let Some(object) = list.find(id) else {
            continue;
        };
        let object_id = list.objects[object].id;
        for other in 0..NUM_HOTKEY_SQUADS {
            if let Some(squad) = list.selections.hotkey_mut(player, other) {
                squad.remove_object_id(object_id);
            }
        }
        if let Some(squad) = list.selections.hotkey_mut(player, hotkey) {
            squad.add_object_id(object_id);
        }
    }
}

/// `Player::processSelectTeamGameMessage`
/// (`reference/.../Player.cpp:3686-3714`): clear the current selection and
/// append the hotkey squad's live objects.
fn process_select_team(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    hotkey: usize,
) {
    let live = live_hotkey_objects(list, ctx, player, hotkey);
    let ids: Vec<ObjectId> = live.iter().map(|&object| list.objects[object].id).collect();
    if let Some(current) = list.selections.current_mut(player) {
        current.clear();
        current.set_ids(ids);
    }
    // `getAcademyStats()->recordControlGroupsUsed()` for a group with any
    // live member.
    if !live.is_empty() {
        if let Some(stats) = crate::academy::stats(ctx, player) {
            stats.control_groups_used += 1;
        }
    }
}

/// `Squad::getLiveObjects` for one hotkey squad, pruning the squad's IDs as
/// retail's `getAllObjects` does.
fn live_hotkey_objects(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    hotkey: usize,
) -> Vec<usize> {
    let ids = match list.selections.hotkey(player, hotkey) {
        Some(squad) => squad.ids().to_vec(),
        None => return Vec::new(),
    };
    let mut kept = Vec::with_capacity(ids.len());
    let mut live = Vec::new();
    for id in ids {
        if let Some(object) = list.find(id) {
            kept.push(id);
            if is_selectable(list, ctx, object) {
                live.push(object);
            }
        }
    }
    if let Some(squad) = list.selections.hotkey_mut(player, hotkey) {
        squad.set_ids(kept);
    }
    live
}

/// `Player::processAddTeamGameMessage`
/// (`reference/.../Player.cpp:3716-3738`): append the hotkey squad's live
/// objects to the current selection.
fn process_add_team(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    hotkey: usize,
) {
    let live = live_hotkey_objects(list, ctx, player, hotkey);
    let ids: Vec<ObjectId> = live.iter().map(|&object| list.objects[object].id).collect();
    if let Some(current) = list.selections.current_mut(player) {
        for id in ids {
            current.add_object_id(id);
        }
    }
}

/// The raw `GameMessageArgument::m_data` read as an `ObjectID`: every variant
/// overlays the same union, so no recorded type is enforced. A
/// `Boolean(false)` reads as 0 (`INVALID_ID`), which the corpus relies on.
pub(crate) fn argument_object_id(argument: &MessageArgument) -> ObjectId {
    match argument {
        MessageArgument::ObjectId(value)
        | MessageArgument::DrawableId(value)
        | MessageArgument::TeamId(value)
        | MessageArgument::Timestamp(value) => *value,
        MessageArgument::Boolean(value) => u32::from(*value),
        MessageArgument::Integer(value) => *value as u32,
        MessageArgument::Real(value) => value.to_bits(),
        MessageArgument::Location(value) => value[0].to_bits(),
        MessageArgument::Pixel(value) => value[0] as u32,
        MessageArgument::PixelRegion(value) => value[0] as u32,
        MessageArgument::WideChar(value) => u32::from(*value),
    }
}

/// The raw union read as `ARGUMENTDATATYPE_BOOLEAN` (`Bool` is one byte).
fn argument_boolean(argument: &MessageArgument) -> bool {
    (argument_object_id(argument) & 0xff) != 0
}

/// `ThePlayerList->getNthPlayer`, with retail's null check turned into an
/// error at the one prologue use that would dereference it.
fn player_index(msg: &Message) -> io::Result<usize> {
    let index = msg.player;
    if index < 0 || index as usize >= MAX_PLAYER_COUNT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("game message from invalid player index {index}"),
        ));
    }
    Ok(index as usize)
}

/// A handler's null-player check: retail asserts and breaks, consuming the
/// message without acting.
fn handler_player(msg: &Message) -> Option<usize> {
    player_index(msg).ok()
}

/// The prologue (`GameLogicDispatch.cpp:362-402`): the transient group of
/// the issuing player's current selection, or `None`.
pub fn prologue(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    msg: &Message,
) -> io::Result<Option<u32>> {
    // `GameLogic::isInGame`: `m_gameMode != GAME_NONE` (`GameLogic.h:399`).
    if ctx.players.game_mode == GameMode::None {
        return Ok(None);
    }
    let kind = msg.kind;
    if !(MSG_BEGIN_NETWORK_MESSAGES..=MSG_END_NETWORK_MESSAGES).contains(&kind) {
        return Ok(None);
    }
    // The CRC and the replay camera are network messages but do not create a
    // selection group (`GameLogicDispatch.cpp:366-368`).
    if kind == MSG_LOGIC_CRC || kind == MSG_SET_REPLAY_CAMERA {
        return Ok(None);
    }

    let player = player_index(msg)?;
    let group = list.ai_groups.create_group();
    fill_group_from_current_selection(list, ctx, player, group);
    if list
        .ai_groups
        .group(group)
        .is_none_or(|group| group.is_empty())
    {
        // An empty group is destroyed at once so the switch can skip it
        // (`GameLogicDispatch.cpp:377-381`).
        list.ai_groups.destroy_group(group);
        return Ok(None);
    }
    if remove_any_objects_not_owned_by_player(list, ctx, group, player) {
        // The removal emptied and destroyed the group
        // (`GameLogicDispatch.cpp:384-387`).
        return Ok(None);
    }
    Ok(Some(group))
}

/// The epilogue (`GameLogicDispatch.cpp:2008-2014`): destroy the transient
/// group if one remains.
pub fn epilogue(list: &mut ObjectList, _msg: &Message, group: Option<u32>) {
    if let Some(group) = group {
        list.ai_groups.destroy_group(group);
    }
}

/// Handle `msg` if its type belongs here.
pub fn handle(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    msg: &Message,
    _group: &mut Option<u32>,
) -> io::Result<bool> {
    match msg.kind {
        // `GameLogicDispatch.cpp:1533-1558`.
        MSG_CREATE_SELECTED_GROUP | MSG_CREATE_SELECTED_GROUP_NO_SOUND => {
            let Some(player) = handler_player(msg) else {
                return Ok(true);
            };
            let Some(first) = msg.arguments.first() else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "game message type {} has no createNewGroup argument",
                        msg.kind
                    ),
                ));
            };
            let create_new_group = argument_boolean(first);
            let mut first_object = true;
            for argument in msg.arguments.iter().skip(1) {
                let id = argument_object_id(argument);
                let Some(object) = list.find(id) else {
                    continue;
                };
                select_object(list, ctx, object, create_new_group && first_object, player);
                first_object = false;
            }
            Ok(true)
        }
        // `GameLogicDispatch.cpp:1585-1596`: the Bool argument is ignored.
        MSG_DESTROY_SELECTED_GROUP => {
            if let Some(player) = handler_player(msg) {
                clear_current_selection(list, player);
            }
            Ok(true)
        }
        // `GameLogicDispatch.cpp:1561-1583`.
        MSG_REMOVE_FROM_SELECTED_GROUP => {
            let Some(player) = handler_player(msg) else {
                return Ok(true);
            };
            for argument in &msg.arguments {
                let id = argument_object_id(argument);
                let Some(object) = list.find(id) else {
                    continue;
                };
                deselect_object(list, ctx, object, player);
            }
            Ok(true)
        }
        // `GameLogicDispatch.cpp:1854-1876`.
        kind if (MSG_CREATE_TEAM0..MSG_CREATE_TEAM0 + 10).contains(&kind) => {
            if let Some(player) = handler_player(msg) {
                process_create_team(list, player, (kind - MSG_CREATE_TEAM0) as usize, msg);
            }
            Ok(true)
        }
        // `GameLogicDispatch.cpp:1878-1900`.
        kind if (MSG_SELECT_TEAM0..MSG_SELECT_TEAM0 + 10).contains(&kind) => {
            if let Some(player) = handler_player(msg) {
                process_select_team(list, ctx, player, (kind - MSG_SELECT_TEAM0) as usize);
            }
            Ok(true)
        }
        // `GameLogicDispatch.cpp:1902-1926`.
        kind if (MSG_ADD_TEAM0..MSG_ADD_TEAM0 + 10).contains(&kind) => {
            if let Some(player) = handler_player(msg) {
                process_add_team(list, ctx, player, (kind - MSG_ADD_TEAM0) as usize);
            }
            Ok(true)
        }
        // `GameLogicDispatch.cpp:1598-1603`: an empty case.
        MSG_SELECTED_GROUP_COMMAND => Ok(true),
        // No case in the switch: the prologue/epilogue still run
        // (`GameLogicDispatch.cpp:415-2010`).
        MSG_AREA_SELECTION => Ok(true),
        _ => Ok(false),
    }
}
