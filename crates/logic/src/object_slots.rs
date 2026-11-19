//! The object list's slots. A slot's index is the object's place in
//! creation order and stays its handle for the rest of the game, so a
//! deleted object's slot is never reused. A long game deletes hundreds of
//! thousands of objects (projectiles, decals, debris), so the slots are
//! kept in blocks, and a block whose every object is gone is freed: its
//! slots read as one shared removed object from then on.
//!
//! Port-only, and nothing a game observes changes. Retail's list walks
//! never meet a deleted object, and the port's walk only the slots in use
//! ([`crate::object::ObjectList::slots`]). The shared removed object has
//! `INVALID_ID`, no modules, no body and no container, as a loaded game's
//! removed slots (`prepare_for_object_load`) already had them, and a game
//! loaded that way keeps every CRC of the game it was saved from.

use crate::object::Object;
use std::ops::{Index, IndexMut};

const BLOCK_BITS: usize = 6;
/// Slots per block.
const BLOCK: usize = 1 << BLOCK_BITS;
const MASK: usize = BLOCK - 1;

type Block = Box<[Object; BLOCK]>;

/// Every object slot ever made, in creation order.
#[derive(Debug, Clone, Default)]
pub struct ObjectSlots {
    /// `None` for a freed block, whose slots all read as `removed`. The
    /// last block's slots past `len` hold `filler`.
    blocks: Vec<Option<Block>>,
    /// Each block's slots whose objects were removed.
    gone: Vec<u64>,
    len: usize,
    /// What a freed block's slot reads as: the first object removed, as
    /// `processDestroyList` left it, or a load's removed slot.
    removed: Option<Box<Object>>,
    /// What a new block's slots hold until objects are pushed into them:
    /// the first object pushed, emptied as a removed slot is.
    filler: Option<Box<Object>>,
    /// Where a write to a freed slot goes. Nothing reads it back: retail
    /// has no object there to write to.
    spare: Option<Box<Object>>,
}

/// `object` as a removed slot has it (`removed_slot`): no ID, no modules,
/// no body and no container.
fn emptied(object: &Object) -> Object {
    let mut object = object.clone();
    object.id = crate::object::INVALID_ID;
    object.modules = Vec::new();
    object.ai_modules = crate::object::AiModules::None;
    object.debris = None;
    object.body = None;
    object.contained_by = None;
    object.disabled_mask = 0;
    object
}

fn block_of(object: &Object) -> Block {
    vec![object.clone(); BLOCK]
        .into_boxed_slice()
        .try_into()
        .unwrap_or_else(|_| unreachable!("a block of BLOCK objects"))
}

impl ObjectSlots {
    /// `len` removed slots, each reading as `removed`.
    pub fn removed(len: usize, removed: Object) -> Self {
        let blocks = len.div_ceil(BLOCK);
        Self {
            blocks: (0..blocks).map(|_| None).collect(),
            gone: vec![u64::MAX; blocks],
            len,
            removed: Some(Box::new(removed)),
            filler: None,
            spare: None,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn push(&mut self, object: Object) {
        let slot = self.len;
        let at = slot >> BLOCK_BITS;
        if at == self.blocks.len() {
            let filler = self
                .filler
                .get_or_insert_with(|| Box::new(emptied(&object)));
            self.blocks.push(Some(block_of(filler)));
            self.gone.push(0);
        } else {
            self.hold(at);
        }
        self.len += 1;
        self.blocks[at].as_mut().expect("a block in use")[slot & MASK] = object;
        self.gone[at] &= !(1 << (slot & MASK));
    }

    pub fn clear(&mut self) {
        self.blocks.clear();
        self.gone.clear();
        self.len = 0;
    }

    /// Whether the slot's block is held, rather than freed.
    pub fn holds(&self, slot: usize) -> bool {
        self.blocks[slot >> BLOCK_BITS].is_some()
    }

    /// Put a loaded object in its slot, in use again.
    pub fn put(&mut self, slot: usize, object: Object) {
        assert!(slot < self.len, "slot {slot} of {}", self.len);
        let at = slot >> BLOCK_BITS;
        self.hold(at);
        self.blocks[at].as_mut().expect("a block in use")[slot & MASK] = object;
        self.gone[at] &= !(1 << (slot & MASK));
    }

    /// The object in the slot is gone (`processDestroyList` emptied it).
    /// Once every slot of a full block is, the block is freed.
    pub fn release(&mut self, slot: usize) {
        let at = slot >> BLOCK_BITS;
        self.hold(at);
        self.gone[at] |= 1 << (slot & MASK);
        if (slot | MASK) >= self.len || self.gone[at] != u64::MAX {
            return;
        }
        let block = self.blocks[at].take().expect("a block in use");
        if self.removed.is_none() {
            self.removed = Some(Box::new(emptied(&block[slot & MASK])));
        }
    }

    pub fn get(&self, slot: usize) -> Option<&Object> {
        (slot < self.len).then(|| &self[slot])
    }

    pub fn get_mut(&mut self, slot: usize) -> Option<&mut Object> {
        (slot < self.len).then(|| &mut self[slot])
    }

    pub fn first(&self) -> Option<&Object> {
        self.get(0)
    }

    /// Every slot in index order.
    pub fn iter(&self) -> impl Iterator<Item = &Object> + '_ {
        (0..self.len).map(move |slot| &self[slot])
    }

    /// The slots of the blocks not freed, in index order. A freed block's
    /// slot is never written through this.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Object> + '_ {
        let len = self.len;
        self.blocks
            .iter_mut()
            .enumerate()
            .filter_map(|(at, block)| block.as_mut().map(|block| (at, block)))
            .flat_map(move |(at, block)| {
                let count = BLOCK.min(len - at * BLOCK);
                block.iter_mut().take(count)
            })
    }

    /// Two distinct slots at once.
    pub fn pair_mut(&mut self, a: usize, b: usize) -> (&mut Object, &mut Object) {
        assert_ne!(a, b, "pair_mut of one slot");
        assert!(a.max(b) < self.len, "slot {} of {}", a.max(b), self.len);
        let (low_slot, high_slot) = (a.min(b), a.max(b));
        let (low_at, high_at) = (low_slot >> BLOCK_BITS, high_slot >> BLOCK_BITS);
        self.hold(low_at);
        self.hold(high_at);
        let (first, second) = if low_at == high_at {
            let block = self.blocks[low_at].as_mut().expect("a block in use");
            let (low, high) = block.split_at_mut(high_slot & MASK);
            (&mut low[low_slot & MASK], &mut high[0])
        } else {
            let (low, high) = self.blocks.split_at_mut(high_at);
            (
                &mut low[low_at].as_mut().expect("a block in use")[low_slot & MASK],
                &mut high[0].as_mut().expect("a block in use")[high_slot & MASK],
            )
        };
        if a < b {
            (first, second)
        } else {
            (second, first)
        }
    }

    /// Make a freed block again from the removed object, for a load to
    /// fill.
    fn hold(&mut self, at: usize) {
        if self.blocks[at].is_none() {
            let removed = self
                .removed
                .as_deref()
                .expect("a freed block without a removed object");
            self.blocks[at] = Some(block_of(removed));
        }
    }

    #[cold]
    #[inline(never)]
    fn removed_object(&self) -> &Object {
        self.removed
            .as_deref()
            .expect("a freed block without a removed object")
    }
}

#[cold]
#[inline(never)]
fn spare<'a>(spare: &'a mut Option<Box<Object>>, removed: &Option<Box<Object>>) -> &'a mut Object {
    let removed = removed
        .as_deref()
        .expect("a freed block without a removed object");
    spare.insert(Box::new(removed.clone()))
}

impl Index<usize> for ObjectSlots {
    type Output = Object;

    #[inline(always)]
    fn index(&self, slot: usize) -> &Object {
        debug_assert!(slot < self.len, "slot {slot} of {}", self.len);
        match &self.blocks[slot >> BLOCK_BITS] {
            Some(block) => &block[slot & MASK],
            None => self.removed_object(),
        }
    }
}

impl IndexMut<usize> for ObjectSlots {
    #[inline(always)]
    fn index_mut(&mut self, slot: usize) -> &mut Object {
        debug_assert!(slot < self.len, "slot {slot} of {}", self.len);
        match &mut self.blocks[slot >> BLOCK_BITS] {
            Some(block) => &mut block[slot & MASK],
            None => spare(&mut self.spare, &self.removed),
        }
    }
}

impl Extend<Object> for ObjectSlots {
    fn extend<I: IntoIterator<Item = Object>>(&mut self, objects: I) {
        for object in objects {
            self.push(object);
        }
    }
}

impl PartialEq for ObjectSlots {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().zip(other.iter()).all(|(a, b)| a == b)
    }
}

impl<'a> IntoIterator for &'a ObjectSlots {
    type Item = &'a Object;
    type IntoIter = Box<dyn Iterator<Item = &'a Object> + 'a>;

    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.iter())
    }
}

impl<'a> IntoIterator for &'a mut ObjectSlots {
    type Item = &'a mut Object;
    type IntoIter = Box<dyn Iterator<Item = &'a mut Object> + 'a>;

    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.iter_mut())
    }
}
