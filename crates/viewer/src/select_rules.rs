//! Retail's selection rules for a left click or a drag box
//! (`SelectionTranslator`'s `MSG_MOUSE_LEFT_CLICK`, `SelectionInfo.cpp`'s
//! `contextCommandForNewSelection` and `CanSelectDrawable`), apart from the
//! picking itself: which of the drawables under the click or in the box
//! become the selection.
//!
//! The port plays retail's alternate mouse (a right click commands), so
//! `contextCommandForNewSelection` never takes a left click as a command:
//! with the alternate mouse it returns false once the current selection's
//! enemies, allies and civilians are counted (`SelectionInfo.cpp:185-201`).

use iron_dunes_logic::object::ObjectId;

/// How the local player stands to an object: `isLocallyControlled`, else
/// `Player::getRelationship` with the object's team.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    Mine,
    Ally,
    Enemy,
    Neutral,
}

/// A drawable `addDrawableToList` let through (`isSelectable`, not fogged,
/// not an undetected stealthy enemy or neutral).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    pub id: ObjectId,
    pub relation: Relation,
    pub structure: bool,
}

/// What the click does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing to select: the click goes on.
    Pass,
    /// `MSG_REMOVE_FROM_SELECTED_GROUP`: shift on a point whose drawables
    /// are all selected.
    Deselect(Vec<ObjectId>),
    /// `MSG_CREATE_SELECTED_GROUP(new_group, ids...)`, after
    /// `deselectAll` when `new_group`.
    Select { ids: Vec<ObjectId>, new_group: bool },
}

/// The click's inputs besides the drawables under it.
#[derive(Debug, Clone, Copy)]
pub struct Click {
    /// A point, not a drag box.
    pub point: bool,
    /// `isInPreferSelectionMode` (shift).
    pub prefer: bool,
}

/// `MSG_MOUSE_LEFT_CLICK` once the drawables are picked
/// (`SelectionXlat.cpp:599-910`). `current` is the selection's relations
/// and structure flags; `all_selected` is `areAllSelected` of the
/// candidates.
pub fn left_click(
    current: &[(Relation, bool)],
    candidates: &[Candidate],
    click: Click,
    all_selected: bool,
) -> Outcome {
    if candidates.is_empty() {
        return Outcome::Pass;
    }
    let count = |r: Relation| candidates.iter().filter(|c| c.relation == r).count();
    let current_count = |r: Relation| current.iter().filter(|c| c.0 == r).count();
    let new_mine = count(Relation::Mine);
    let new_mine_buildings = candidates
        .iter()
        .filter(|c| c.relation == Relation::Mine && c.structure)
        .count();
    let (new_enemies, new_civilians, new_friends) = (
        count(Relation::Enemy),
        count(Relation::Neutral),
        count(Relation::Ally),
    );
    let current_mine_buildings = current
        .iter()
        .filter(|c| c.0 == Relation::Mine && c.1)
        .count();

    let mut add_to_group = click.prefer;
    if current_count(Relation::Enemy) > 0
        || current_count(Relation::Neutral) > 0
        || current_count(Relation::Ally) > 0
        || current_mine_buildings > 0
    {
        add_to_group = false;
    }
    let (mut mine, mut mine_buildings) = (false, false);
    let (mut enemies, mut civilians, mut friends) = (false, false, false);
    if new_mine > 0 {
        mine = true;
        if new_mine_buildings == 1 && new_mine == 1 {
            add_to_group = false;
            mine_buildings = true;
        } else if new_mine_buildings > 0 {
            // One building and nothing else selectable: the drag gets the
            // building. The candidates are all selectable here, so any
            // other drawable or a second building spoils it.
            let mut building = None;
            let only_one = candidates.iter().all(|c| {
                if c.structure {
                    *building.get_or_insert(c.id) == c.id
                } else {
                    false
                }
            });
            if only_one {
                add_to_group = false;
                mine_buildings = true;
            }
        }
    } else if new_enemies > 0 && new_civilians > 0 && new_friends > 0 {
        return Outcome::Pass;
    } else if new_enemies == 1 {
        add_to_group = false;
        enemies = true;
    } else if new_civilians == 1 {
        add_to_group = false;
        civilians = true;
    } else if new_friends == 1 {
        add_to_group = false;
        friends = true;
    }
    if !(mine || enemies || civilians || friends) {
        return Outcome::Pass;
    }
    if click.prefer && click.point && all_selected {
        return Outcome::Deselect(candidates.iter().map(|c| c.id).collect());
    }
    let ids = candidates
        .iter()
        .filter(|c| match c.relation {
            Relation::Mine => mine && (!c.structure || mine_buildings),
            Relation::Enemy => !mine && enemies,
            Relation::Neutral => !mine && civilians,
            Relation::Ally => !mine && friends,
        })
        .map(|c| c.id)
        .collect();
    Outcome::Select {
        ids,
        new_group: !add_to_group,
    }
}

/// What `CanSelectDrawable` reads of an object.
#[derive(Debug, Clone, Copy, Default)]
pub struct Selectability {
    pub effectively_dead: bool,
    pub always_selectable: bool,
    /// `KINDOF_SELECTABLE`.
    pub selectable_kind: bool,
    pub force_attackable: bool,
    /// `isDrawableEffectivelyHidden`.
    pub hidden: bool,
    pub structure: bool,
    /// `OBJECT_STATUS_UNSELECTABLE` or `OBJECT_STATUS_MASKED`.
    pub unselectable_status: bool,
    /// `Object::isSelectable`.
    pub is_selectable: bool,
    pub mine: bool,
}

/// `CanSelectDrawable` (`SelectionXlat.cpp:128-215`) without its GUI test
/// (a window over the drawable's screen point), which the caller makes.
pub fn can_select(o: &Selectability, drag: bool) -> bool {
    if o.effectively_dead && !o.always_selectable {
        return false;
    }
    if !o.selectable_kind && o.force_attackable {
        return false;
    }
    if o.hidden {
        return false;
    }
    if drag && o.structure {
        return false;
    }
    if o.unselectable_status || !o.is_selectable {
        return false;
    }
    !(drag && !o.mine)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(id: ObjectId, relation: Relation, structure: bool) -> Candidate {
        Candidate {
            id,
            relation,
            structure,
        }
    }

    const POINT: Click = Click {
        point: true,
        prefer: false,
    };
    const DRAG: Click = Click {
        point: false,
        prefer: false,
    };

    fn select(ids: &[ObjectId], new_group: bool) -> Outcome {
        Outcome::Select {
            ids: ids.to_vec(),
            new_group,
        }
    }

    #[test]
    fn a_click_selects_one_enemy_neutral_or_ally() {
        for r in [Relation::Enemy, Relation::Neutral, Relation::Ally] {
            assert_eq!(
                left_click(&[], &[c(7, r, false)], POINT, false),
                select(&[7], true)
            );
            // An enemy structure too: only the local player's need the
            // one-building rule.
            assert_eq!(
                left_click(&[], &[c(7, r, true)], POINT, false),
                select(&[7], true)
            );
        }
    }

    #[test]
    fn a_drag_over_mixed_units_keeps_only_mine() {
        let box_ = [
            c(1, Relation::Mine, false),
            c(2, Relation::Enemy, false),
            c(3, Relation::Mine, false),
            c(4, Relation::Neutral, false),
            c(5, Relation::Mine, true),
        ];
        assert_eq!(left_click(&[], &box_, DRAG, false), select(&[1, 3], true));
    }

    #[test]
    fn a_drag_over_several_enemies_selects_none_but_one_is_taken() {
        let two = [c(2, Relation::Enemy, false), c(3, Relation::Enemy, false)];
        assert_eq!(left_click(&[], &two, DRAG, false), Outcome::Pass);
        let three_kinds = [
            c(2, Relation::Enemy, false),
            c(3, Relation::Neutral, false),
            c(4, Relation::Ally, false),
        ];
        assert_eq!(left_click(&[], &three_kinds, DRAG, false), Outcome::Pass);
        // `newCountEnemies == 1`: Kris's 2003 fix made it a visible one.
        assert_eq!(
            left_click(&[], &[c(2, Relation::Enemy, false)], DRAG, false),
            select(&[2], true)
        );
    }

    #[test]
    fn one_own_building_alone_is_selected_and_never_added() {
        let shift = Click {
            point: true,
            prefer: true,
        };
        let current = [(Relation::Mine, false)];
        assert_eq!(
            left_click(&current, &[c(9, Relation::Mine, true)], shift, false),
            select(&[9], true)
        );
        // Dragged with a unit, the building stays out.
        let box_ = [c(9, Relation::Mine, true), c(1, Relation::Mine, false)];
        assert_eq!(left_click(&[], &box_, DRAG, false), select(&[1], true));
        // Dragged alone (listed twice, as a garrison's riders list it),
        // it is taken.
        let alone = [c(9, Relation::Mine, true), c(9, Relation::Mine, true)];
        assert_eq!(left_click(&[], &alone, DRAG, false), select(&[9, 9], true));
    }

    #[test]
    fn shift_adds_to_own_units_but_not_to_an_enemy() {
        let shift = Click {
            point: true,
            prefer: true,
        };
        let mine = [(Relation::Mine, false)];
        assert_eq!(
            left_click(&mine, &[c(4, Relation::Mine, false)], shift, false),
            select(&[4], false)
        );
        let enemy = [(Relation::Enemy, false)];
        assert_eq!(
            left_click(&enemy, &[c(4, Relation::Mine, false)], shift, false),
            select(&[4], true)
        );
        assert_eq!(
            left_click(&mine, &[c(4, Relation::Mine, false)], shift, true),
            Outcome::Deselect(vec![4])
        );
    }

    #[test]
    fn can_select_follows_can_select_drawable() {
        let unit = Selectability {
            selectable_kind: true,
            is_selectable: true,
            ..Default::default()
        };
        assert!(can_select(&unit, false));
        // Drags take only the local player's units, never structures.
        assert!(!can_select(&unit, true));
        let mine = Selectability { mine: true, ..unit };
        assert!(can_select(&mine, true));
        let building = Selectability {
            structure: true,
            ..mine
        };
        assert!(can_select(&building, false));
        assert!(!can_select(&building, true));
        for o in [
            Selectability {
                effectively_dead: true,
                ..unit
            },
            Selectability {
                hidden: true,
                ..unit
            },
            Selectability {
                unselectable_status: true,
                ..unit
            },
            Selectability {
                is_selectable: false,
                ..unit
            },
            Selectability {
                selectable_kind: false,
                force_attackable: true,
                ..unit
            },
        ] {
            assert!(!can_select(&o, false), "{o:?}");
        }
        let dead_but_always = Selectability {
            effectively_dead: true,
            always_selectable: true,
            ..unit
        };
        assert!(can_select(&dead_but_always, false));
    }
}
