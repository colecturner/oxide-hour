//! `GameLogic`'s object lookup table: each object's slot by its ID.
//!
//! Port-only representation. Retail keeps a vector indexed by ID
//! (`m_objVector`, grown as IDs are allocated); the port's IDs are also
//! handed out in order from 1, so a table indexed by ID finds a slot with
//! one read. An ID past [`DIRECT`] (only a hand-made or corrupt save has
//! one) goes to an ordered map instead. Only lookups, inserts and removals
//! reach the table, never its order, so nothing a game observes changes.

use crate::object::ObjectId;
use std::collections::BTreeMap;

/// IDs below this are kept in the direct table.
const DIRECT: u32 = 1 << 24;
/// A direct entry with no object.
const NONE: u32 = u32::MAX;

#[derive(Debug, Clone, Default)]
pub struct IdLookup {
    direct: Vec<u32>,
    far: BTreeMap<ObjectId, usize>,
}

impl IdLookup {
    #[inline]
    pub fn get(&self, id: ObjectId) -> Option<usize> {
        if id < DIRECT {
            match self.direct.get(id as usize) {
                Some(&slot) if slot != NONE => Some(slot as usize),
                _ => None,
            }
        } else {
            self.far.get(&id).copied()
        }
    }

    pub fn insert(&mut self, id: ObjectId, slot: usize) {
        if id < DIRECT && slot < NONE as usize {
            let at = id as usize;
            if at >= self.direct.len() {
                self.direct.resize(at + 1, NONE);
            }
            self.direct[at] = slot as u32;
        } else {
            self.far.insert(id, slot);
        }
    }

    pub fn remove(&mut self, id: ObjectId) {
        if id < DIRECT {
            if let Some(entry) = self.direct.get_mut(id as usize) {
                *entry = NONE;
            }
        }
        self.far.remove(&id);
    }

    pub fn clear(&mut self) {
        self.direct.clear();
        self.far.clear();
    }

    /// Every entry, by ID.
    fn entries(&self) -> impl Iterator<Item = (ObjectId, usize)> + '_ {
        self.direct
            .iter()
            .enumerate()
            .filter(|&(_, &slot)| slot != NONE)
            .map(|(id, &slot)| (id as ObjectId, slot as usize))
            .chain(self.far.iter().map(|(&id, &slot)| (id, slot)))
    }
}

impl PartialEq for IdLookup {
    fn eq(&self, other: &Self) -> bool {
        self.entries().eq(other.entries())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_inserted_ids_near_and_far() {
        let mut lookup = IdLookup::default();
        lookup.insert(5, 2);
        lookup.insert(DIRECT + 7, 9);
        lookup.insert(0, 1);
        assert_eq!(lookup.get(5), Some(2));
        assert_eq!(lookup.get(DIRECT + 7), Some(9));
        assert_eq!(lookup.get(0), Some(1));
        assert_eq!(lookup.get(4), None);
        assert_eq!(lookup.get(1000), None);
        lookup.remove(5);
        lookup.remove(DIRECT + 7);
        assert_eq!(lookup.get(5), None);
        assert_eq!(lookup.get(DIRECT + 7), None);
    }

    #[test]
    fn equal_tables_compare_by_entries() {
        let mut a = IdLookup::default();
        let mut b = IdLookup::default();
        a.insert(3, 1);
        a.insert(9, 2);
        a.remove(9);
        b.insert(3, 1);
        assert_eq!(a, b);
        b.insert(4, 1);
        assert_ne!(a, b);
    }
}
