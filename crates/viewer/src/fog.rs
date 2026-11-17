//! What the local player sees of the objects in a live game, as the
//! retail client decides it each frame (observers' replays draw
//! everything):
//!
//! - `PartitionData::getShroudedStatus`: an always visible object, or one
//!   out of the partition, is clear; off the map, or on wholly shrouded
//!   cells, shrouded and never seen; on some clear cell clear or partly
//!   clear, and seen. On fogged cells (some perhaps shrouded) an object
//!   with a ghost object (immobile, drawn by no `W3DDefaultDraw`) is
//!   fogged only if it is neutral, or a building the player has seen and
//!   not a mine; anything else with a ghost is shrouded, and an object
//!   without one stays fogged.
//! - `GameClient::update`: a drawable is fully obscured by the shroud
//!   (`setFullyObscuredByShroud`, so `W3DModelDraw` hides it) when it is
//!   fogged or worse, unless the scene drew it clear within the last two
//!   seconds (five for the effectively dead, so a dying plane is seen to
//!   crash; `RTS3DScene::renderOneObject`'s `m_shroudClearFrame`).
//! - The ghost object (`W3DGhostObject`): a snapshot of the drawable's
//!   models is taken when its status turns fogged from anything better,
//!   and drawn while it stays fogged, also after the object is gone
//!   (`updateOrphanedObjects`), until the player sees its cells again or
//!   they turn wholly shrouded.
//! - `StealthUpdate::calcStealthedStatusForPlayer`: a stealthed object not
//!   detected and not allied to the local player is invisible
//!   (`STEALTHLOOK_INVISIBLE` hides the drawable), unless it disguises as
//!   the other team or is effectively dead.
//!
//! The player's memory of what it has seen (`m_everSeenByPlayer`) is kept
//! here, so drawing never changes the logic's state. Ghosts are drawn with
//! the shroud's shading over the scene rather than the fogged lighting
//! environment.

use crate::models::{ModelInstance, Rows};
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::thing::KIND_OF_NAMES;
use iron_dunes_logic::object::{NewObjectContext, ObjectId, ObjectList, OBJECT_STATUS_DESTROYED};
use iron_dunes_logic::partition::CellShroudStatus;
use iron_dunes_logic::player::Relationship;
use std::collections::{HashMap, HashSet};

/// `ObjectShroudStatus`, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Invalid,
    Clear,
    PartialClear,
    Fogged,
    Shrouded,
}

/// `LOGICFRAMES_PER_SECOND`.
const LOGIC_FRAMES_PER_SECOND: u32 = 30;

/// `OBJECT_STATUS_STEALTHED` and `OBJECT_STATUS_DETECTED`.
const OBJECT_STATUS_STEALTHED: u128 = 1 << 16;
const OBJECT_STATUS_DETECTED: u128 = 1 << 17;

pub(crate) fn kind_bit(name: &str) -> u128 {
    1 << KIND_OF_NAMES
        .iter()
        .position(|kind| *kind == name)
        .expect("a KindOf name")
}

/// A ghost object's snapshot for the local player: the models as they
/// were drawn, their bones, and the cells it covers.
#[derive(Debug, Clone, Default)]
pub struct Ghost {
    pub models: Vec<ModelInstance>,
    /// Bone transforms, the models' `bone_base` counting from 0.
    pub palette: Vec<Rows>,
    cells: Vec<usize>,
    /// The parent object is gone (`m_parentObject == NULL`).
    orphaned: bool,
}

/// The local player's view of each object.
#[derive(Debug, Default)]
pub struct Fog {
    /// `m_everSeenByPlayer` for the local player.
    ever_seen: HashSet<ObjectId>,
    /// `m_shroudednessPrevious` for the local player.
    previous: HashMap<ObjectId, Status>,
    /// `Drawable::m_shroudClearFrame`.
    clear_frame: HashMap<ObjectId, u32>,
    /// Drawables fully obscured by the shroud or hidden by stealth.
    hidden: HashSet<ObjectId>,
    /// Drawables fully obscured by the shroud (`getFullyObscuredByShroud`).
    pub obscured: HashSet<ObjectId>,
    /// The ghost objects with a snapshot.
    pub ghosts: HashMap<ObjectId, Ghost>,
}

/// `Team::getRelationship` toward the player's default team: the team's
/// overrides toward that team and its player, then its player's view.
pub(crate) fn team_relationship(
    ctx: &NewObjectContext<'_>,
    team: usize,
    player: usize,
) -> Relationship {
    let players = &ctx.players.players;
    let Some(their) = players.get(player).and_then(|p| p.default_team) else {
        return Relationship::Neutral;
    };
    let t = &ctx.teams.teams[team];
    if let Some(&r) = t
        .team_relations
        .get(&their)
        .or_else(|| t.player_relations.get(&player))
    {
        return r;
    }
    let owner = ctx.teams.prototypes[t.prototype].owner;
    players.get(owner).map_or(Relationship::Neutral, |p| {
        p.get_relationship(ctx.teams, their)
    })
}

/// `Object::getShroudedStatus(player) >= OBJECTSHROUD_FOGGED`, as
/// `ParticleSystem::update` asks it of an attached object, without the
/// ghost and memory bookkeeping (which only turns fogged into shrouded).
/// `player` `None` is a replay's observer, whose map is revealed
/// (`revealMapForPlayerPermanently`): only an object off the map, with
/// no partition cells, is shrouded for it. An always visible object, one
/// out of the partition, or any object before the partition's first
/// update (`OBJECTSHROUD_INVALID`, below fogged) is not.
pub fn fogged_or_worse(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    player: Option<usize>,
) -> bool {
    let thing = &ctx.things.templates[list.objects[object].template];
    if thing.kind_of & kind_bit("ALWAYS_VISIBLE") != 0 {
        return false;
    }
    let pm = &list.partition;
    let Some(data) = pm.data.get(object).and_then(Option::as_ref) else {
        return false;
    };
    if !pm.updated_since_last_reset {
        return false;
    }
    if data.cells.is_empty() {
        return true;
    }
    let Some(player) = player else {
        return false;
    };
    data.cells
        .iter()
        .all(|&c| pm.cells[c].shroud_status(player) != CellShroudStatus::Clear)
}

/// `calcStealthedStatusForPlayer(...) == STEALTHLOOK_INVISIBLE`.
pub fn invisible_by_stealth(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    player: usize,
) -> bool {
    let o = &list.objects[object];
    if o.effectively_dead
        || o.status & OBJECT_STATUS_STEALTHED == 0
        || o.status & OBJECT_STATUS_DETECTED != 0
    {
        return false;
    }
    let template = &ctx.things.templates[o.template];
    // `canDisguise`: a disguised enemy shows its disguise.
    let disguises = template.behavior_modules.iter().any(|n| {
        matches!(&ctx.things.module_data[n.data].data,
            ModuleData::StealthUpdate(d) if d.team_disguised)
    });
    !disguises && team_relationship(ctx, o.team, player) != Relationship::Allies
}

impl Fog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the drawable of `id` is drawn.
    pub fn shown(&self, id: ObjectId) -> bool {
        !self.hidden.contains(&id)
    }

    /// `PartitionData::getShroudedStatus(player)`, noting what the player
    /// has seen and taking or freeing ghost snapshots: `snap` collects
    /// the objects whose snapshot is to be taken.
    fn status(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        object: usize,
        player: usize,
        snap: &mut Vec<usize>,
    ) -> Status {
        let o = &list.objects[object];
        let thing = &ctx.things.templates[o.template];
        if thing.kind_of & kind_bit("ALWAYS_VISIBLE") != 0 {
            return Status::Clear;
        }
        let pm = &list.partition;
        let Some(data) = pm.data.get(object).and_then(Option::as_ref) else {
            return Status::Clear;
        };
        if !pm.updated_since_last_reset {
            return Status::Invalid;
        }
        let immobile = thing.kind_of & kind_bit("IMMOBILE") != 0;
        let has_ghost = immobile
            && !thing
                .draw_modules
                .iter()
                .any(|d| d.name == b"W3DDefaultDraw");
        let (mut shrouded, mut fogged) = (0, 0);
        for &c in &data.cells {
            match pm.cells[c].shroud_status(player) {
                CellShroudStatus::Shrouded => shrouded += 1,
                CellShroudStatus::Fogged => fogged += 1,
                CellShroudStatus::Clear => {}
            }
        }
        let count = data.cells.len();
        let previous = self.previous.get(&o.id).copied().unwrap_or(Status::Invalid);
        let status = if count == 0 {
            self.ever_seen.remove(&o.id);
            Status::Shrouded
        } else if shrouded == count {
            self.ever_seen.remove(&o.id);
            if previous == Status::Fogged {
                self.ghosts.remove(&o.id);
            }
            Status::Shrouded
        } else if shrouded + fogged == count {
            let mut status = Status::Fogged;
            if has_ghost {
                let neutral =
                    ctx.players.players.get(player).is_none_or(|p| {
                        p.get_relationship(ctx.teams, o.team) == Relationship::Neutral
                    });
                if neutral {
                    if !immobile {
                        status = Status::Shrouded;
                    }
                } else if !(immobile && self.ever_seen.contains(&o.id))
                    || thing.kind_of & kind_bit("MINE") != 0
                {
                    status = Status::Shrouded;
                }
                // `W3DGhostObject::snapShot` returns at once for a
                // drawable `isDrawableEffectivelyHidden` (an undetected
                // enemy's stealth hides it): nobody sees it, so it leaves
                // no ghost.
                if status == Status::Fogged
                    && previous < Status::Fogged
                    && !invisible_by_stealth(list, ctx, object, player)
                {
                    snap.push(object);
                }
            }
            status
        } else {
            self.ever_seen.insert(o.id);
            if previous == Status::Fogged {
                self.ghosts.remove(&o.id);
            }
            if shrouded == 0 && fogged == 0 {
                Status::Clear
            } else {
                Status::PartialClear
            }
        };
        if count > 0 {
            self.previous.insert(o.id, status);
        }
        status
    }

    /// `GameClient::update`'s pass over the drawables for the local
    /// `player` on frame `now`, before they update: which are hidden, and
    /// which ghosts take a snapshot (returned; [`Fog::snapshot`] stores
    /// it). Orphaned ghosts go once their cells are no longer fogged.
    pub fn update(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        player: usize,
        now: u32,
    ) -> Vec<usize> {
        let mut snap = Vec::new();
        self.hidden.clear();
        self.obscured.clear();
        let mut alive = HashSet::new();
        for &index in &list.registered {
            let o = &list.objects[index];
            if o.status & OBJECT_STATUS_DESTROYED != 0 || o.contained_by.is_some() {
                continue;
            }
            alive.insert(o.id);
            let mut ss = self.status(list, ctx, index, player, &mut snap);
            if ss == Status::Clear {
                self.clear_frame.insert(o.id, now);
            } else if ss >= Status::Fogged {
                if let Some(&clear) = self.clear_frame.get(&o.id).filter(|&&f| f != 0) {
                    let mut limit = 2 * LOGIC_FRAMES_PER_SECOND;
                    if o.effectively_dead {
                        limit += 3 * LOGIC_FRAMES_PER_SECOND;
                    }
                    if now < limit + clear {
                        ss = Status::PartialClear;
                    }
                }
            }
            if ss >= Status::Fogged {
                self.obscured.insert(o.id);
                self.hidden.insert(o.id);
            } else if invisible_by_stealth(list, ctx, index, player) {
                self.hidden.insert(o.id);
            }
        }
        // The objects gone: their ghosts are orphaned, and hold on while
        // every cell they cover is fogged or shrouded, but not all
        // shrouded.
        let pm = &list.partition;
        self.ghosts.retain(|id, ghost| {
            if alive.contains(id) {
                return true;
            }
            ghost.orphaned = true;
            let (mut shrouded, mut fogged) = (0, 0);
            for &c in &ghost.cells {
                match pm.cells.get(c).map(|cell| cell.shroud_status(player)) {
                    Some(CellShroudStatus::Shrouded) => shrouded += 1,
                    Some(CellShroudStatus::Fogged) => fogged += 1,
                    _ => {}
                }
            }
            let count = ghost.cells.len();
            count > 0 && shrouded != count && shrouded + fogged == count
        });
        self.previous.retain(|id, _| alive.contains(id));
        self.clear_frame.retain(|id, _| alive.contains(id));
        self.ever_seen.retain(|id| alive.contains(id));
        snap
    }

    /// Stores the snapshot of `object`'s drawn models (`snapShot`).
    pub fn snapshot(
        &mut self,
        list: &ObjectList,
        object: usize,
        models: &[ModelInstance],
        palette: &[Rows],
    ) {
        let o = &list.objects[object];
        let cells = list
            .partition
            .data
            .get(object)
            .and_then(Option::as_ref)
            .map(|d| d.cells.clone())
            .unwrap_or_default();
        self.ghosts.insert(
            o.id,
            Ghost {
                models: models.to_vec(),
                palette: palette.to_vec(),
                cells,
                orphaned: false,
            },
        );
    }

    /// The objects whose ghosts [`Fog::drawn_ghosts`] draws.
    pub fn drawn_ghost_ids(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.ghosts
            .iter()
            .filter(|(id, g)| g.orphaned || self.hidden.contains(id))
            .map(|(&id, _)| id)
    }

    /// Every ghost to draw: those whose object is hidden or gone.
    pub fn drawn_ghosts(&self) -> impl Iterator<Item = &Ghost> {
        self.ghosts
            .iter()
            .filter(|(id, g)| g.orphaned || self.hidden.contains(id))
            .map(|(_, g)| g)
    }
}
