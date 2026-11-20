//! Who hears a sound: `AudioManager::shouldPlayLocally` (the `PLAYER`,
//! `ALLIES`, `ENEMIES` and `EVERYONE` type bits against the sound's owning
//! player) and the shroud test in `SoundManager::canPlayNow` (`SHROUDED`
//! sounds from cells the local player has not cleared are culled).

use super::bank::{ST_ALLIES, ST_ENEMIES, ST_EVERYONE, ST_PLAYER, ST_UI};
use oxide_hour_logic::object::{NewObjectContext, ObjectId, ObjectList};
use oxide_hour_logic::partition::CellShroudStatus;
use oxide_hour_logic::player::Relationship;
use std::collections::HashMap;

/// Answers whether a world position is `CELLSHROUD_CLEAR` for the local
/// player.
pub type ShroudQuery = Box<dyn Fn([f32; 3]) -> bool + Send>;

/// The local player's view of a frame, taken from the logic's state.
#[derive(Debug, Clone, Default)]
pub struct View {
    /// `rts::getObservedOrLocalPlayer()`'s index.
    pub local: usize,
    /// Whether the local player has a default team (`getDefaultTeam`).
    pub local_team: bool,
    /// `getNthPlayer(p)->getRelationship(localPlayer->getDefaultTeam())`
    /// for each player `p`.
    pub relations: Vec<Relationship>,
    /// Each live object's controlling player (`getControllingPlayer`).
    pub owners: HashMap<ObjectId, usize>,
    shroud: Option<ShroudGrid>,
}

/// The partition cells' shroud for the local player.
#[derive(Debug, Clone)]
struct ShroudGrid {
    cell_size_inv: f32,
    count: [i32; 2],
    clear: Vec<bool>,
}

impl View {
    /// The view for `local` after a logic frame, with the shroud of
    /// `list`'s partition cells.
    pub fn from_logic(local: usize, list: &ObjectList, ctx: &NewObjectContext<'_>) -> Self {
        let players = &ctx.players.players;
        let local_default = players.get(local).and_then(|p| p.default_team);
        let relations = players
            .iter()
            .map(|p| match local_default {
                Some(team) => p.get_relationship(ctx.teams, team),
                None => Relationship::Neutral,
            })
            .collect();
        let owners = list
            .registered
            .iter()
            .map(|&i| {
                let object = &list.objects[i];
                (object.id, controlling_player(ctx, object.team))
            })
            .collect();
        let partition = &list.partition;
        let shroud = (local < players.len()).then(|| ShroudGrid {
            cell_size_inv: partition.cell_size_inv,
            count: partition.cell_count,
            clear: partition
                .cells
                .iter()
                .map(|c| c.shroud_status(local) == CellShroudStatus::Clear)
                .collect(),
        });
        Self {
            local,
            local_team: local_default.is_some(),
            relations,
            owners,
            shroud,
        }
    }

    /// `PartitionManager::getShroudStatusForPlayer(local, pos) ==
    /// CELLSHROUD_CLEAR`; off the grid is shrouded. Without the partition
    /// everything is clear.
    pub fn is_clear(&self, at: [f32; 3]) -> bool {
        let Some(grid) = &self.shroud else {
            return true;
        };
        // `worldToCell`: `REAL_TO_INT_FLOOR(x * m_cellSizeInv)`.
        let x = (at[0] * grid.cell_size_inv).floor() as i32;
        let y = (at[1] * grid.cell_size_inv).floor() as i32;
        let [cx, cy] = grid.count;
        if x < 0 || y < 0 || x >= cx || y >= cy {
            return false;
        }
        grid.clear
            .get((y * cx + x) as usize)
            .copied()
            .unwrap_or(false)
    }

    /// `AudioEventRTS::getPlayerIndex`: the owning object's controlling
    /// player while it lives, else the index set on the event.
    pub fn player_of(&self, owner: Option<ObjectId>, set: Option<usize>) -> Option<usize> {
        owner.and_then(|id| self.owners.get(&id).copied()).or(set)
    }

    /// `AudioManager::shouldPlayLocally` for an event with `type_bits`
    /// owned by `owner` (`getNthPlayer(getPlayerIndex())`).
    pub fn should_play_locally(&self, type_bits: u32, music: bool, owner: Option<usize>) -> bool {
        should_play_locally(
            type_bits,
            music,
            owner,
            Some(self.local),
            self.local_team,
            |p| {
                self.relations
                    .get(p)
                    .copied()
                    .unwrap_or(Relationship::Neutral)
            },
        )
    }
}

/// `Object::getControllingPlayer` through the team's prototype owner.
pub fn controlling_player(ctx: &NewObjectContext<'_>, team: usize) -> usize {
    let prototype = ctx.teams.teams[team].prototype;
    ctx.teams.prototypes[prototype].owner
}

/// `AudioManager::shouldPlayLocally`, in its order of tests. `local` is
/// the observed or local player (`None` for an observer looking at no
/// one); `relation(p)` is player `p`'s relationship to the local default
/// team.
pub fn should_play_locally(
    type_bits: u32,
    music: bool,
    owner: Option<usize>,
    local: Option<usize>,
    local_team: bool,
    relation: impl Fn(usize) -> Relationship,
) -> bool {
    // Music always plays locally.
    if music {
        return true;
    }
    // No player restriction: `DEBUG_CRASH`, then everyone.
    if type_bits & (ST_PLAYER | ST_ALLIES | ST_ENEMIES | ST_EVERYONE) == 0 {
        return true;
    }
    if type_bits & ST_EVERYONE != 0 {
        return true;
    }
    // A player interface sound without a player plays.
    if type_bits & ST_PLAYER != 0 && type_bits & ST_UI != 0 && owner.is_none() {
        return true;
    }
    let Some(owner) = owner else {
        return false;
    };
    let Some(local) = local else {
        return false;
    };
    if !local_team {
        return false;
    }
    if type_bits & ST_PLAYER != 0 {
        return owner == local;
    }
    if type_bits & ST_ALLIES != 0 {
        // PLAYER was not set, so the local player's own sounds are out.
        return owner != local && relation(owner) == Relationship::Allies;
    }
    if type_bits & ST_ENEMIES != 0 {
        return relation(owner) == Relationship::Enemies;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relation(p: usize) -> Relationship {
        // Player 1 is local, 2 is allied, 3 is an enemy, 0 neutral.
        match p {
            1 | 2 => Relationship::Allies,
            3 => Relationship::Enemies,
            _ => Relationship::Neutral,
        }
    }

    fn plays(bits: u32, owner: Option<usize>) -> bool {
        should_play_locally(bits, false, owner, Some(1), true, relation)
    }

    #[test]
    fn player_masks() {
        // Unrestricted and EVERYONE sounds play for anyone, or no one.
        assert!(plays(0, None));
        assert!(plays(ST_EVERYONE | ST_PLAYER, Some(3)));
        // PLAYER: only the local player's own.
        assert!(plays(ST_PLAYER, Some(1)));
        assert!(!plays(ST_PLAYER, Some(2)));
        assert!(!plays(ST_PLAYER, None));
        // A PLAYER UI sound with no owner plays.
        assert!(plays(ST_PLAYER | ST_UI, None));
        // ALLIES: allied others, never the local player itself.
        assert!(plays(ST_ALLIES, Some(2)));
        assert!(!plays(ST_ALLIES, Some(1)));
        assert!(!plays(ST_ALLIES, Some(3)));
        // PLAYER wins over ALLIES; ALLIES over ENEMIES.
        assert!(!plays(ST_PLAYER | ST_ALLIES, Some(2)));
        assert!(!plays(ST_ALLIES | ST_ENEMIES, Some(3)));
        assert!(plays(ST_ENEMIES, Some(3)));
        assert!(!plays(ST_ENEMIES, Some(0)));
        // No local player or default team: owned sounds are refused.
        assert!(!should_play_locally(
            ST_PLAYER,
            false,
            Some(1),
            None,
            true,
            relation
        ));
        assert!(!should_play_locally(
            ST_PLAYER,
            false,
            Some(1),
            Some(1),
            false,
            relation
        ));
        // Music always plays.
        assert!(should_play_locally(
            ST_PLAYER, true, None, None, false, relation
        ));
    }

    #[test]
    fn shroud_grid() {
        let view = View {
            shroud: Some(ShroudGrid {
                cell_size_inv: 0.1,
                count: [2, 2],
                clear: vec![true, false, false, true],
            }),
            ..View::default()
        };
        assert!(view.is_clear([5.0, 5.0, 0.0]));
        assert!(!view.is_clear([15.0, 5.0, 0.0]));
        assert!(view.is_clear([19.9, 19.9, 0.0]));
        // Off the grid is shrouded.
        assert!(!view.is_clear([-0.1, 5.0, 0.0]));
        assert!(!view.is_clear([25.0, 5.0, 0.0]));
        assert!(View::default().is_clear([-5.0, 0.0, 0.0]));
    }
}
