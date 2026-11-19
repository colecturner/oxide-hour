//! The object list's slots. A slot's index is the object's place in
//! creation order and stays its handle for the rest of the game, so a
//! deleted object's slot is never reused. A long game deletes hundreds of
//! thousands of objects (projectiles, decals, debris), so the slots are
//! kept in chunks, and a chunk whose every object is gone is freed: its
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

const CHUNK_BITS: usize = 6;
/// Slots per chunk.
const CHUNK: usize = 1 << CHUNK_BITS;

/// The `gone` mask of a chunk of `count` slots that are all gone.
const fn all_gone(count: usize) -> u64 {
    if count >= 64 {
        u64::MAX
    } else {
        (1 << count) - 1
    }
}

#[derive(Debug, Clone)]
struct Chunk {
    objects: Vec<Object>,
    /// The slots whose objects were removed.
    gone: u64,
}

/// Every object slot ever made, in creation order.
#[derive(Debug, Clone, Default)]
pub struct ObjectSlots {
    /// `None` for a freed chunk, whose slots all read as `removed`.
    chunks: Vec<Option<Chunk>>,
    len: usize,
    /// What a freed chunk's slot reads as: the first object removed, as
    /// `processDestroyList` left it, or a load's removed slot.
    removed: Option<Box<Object>>,
}

impl ObjectSlots {
    /// `len` removed slots, each reading as `removed`.
    pub fn removed(len: usize, removed: Object) -> Self {
        Self {
            chunks: (0..len.div_ceil(CHUNK)).map(|_| None).collect(),
            len,
            removed: Some(Box::new(removed)),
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
        let at = slot >> CHUNK_BITS;
        if at == self.chunks.len() {
            self.chunks.push(Some(Chunk {
                objects: Vec::with_capacity(CHUNK),
                gone: 0,
            }));
        }
        let chunk = self.chunk_mut(at);
        chunk.objects.push(object);
        chunk.gone &= !(1 << (slot % CHUNK));
        self.len += 1;
    }

    pub fn clear(&mut self) {
        self.chunks.clear();
        self.len = 0;
    }

    /// Whether the slot's chunk is held, rather than freed.
    pub fn holds(&self, slot: usize) -> bool {
        self.chunks[slot >> CHUNK_BITS].is_some()
    }

    /// Put a loaded object in its slot, in use again.
    pub fn put(&mut self, slot: usize, object: Object) {
        assert!(slot < self.len, "slot {slot} of {}", self.len);
        let chunk = self.chunk_mut(slot >> CHUNK_BITS);
        chunk.objects[slot % CHUNK] = object;
        chunk.gone &= !(1 << (slot % CHUNK));
    }

    /// The object in the slot is gone (`processDestroyList` emptied it).
    /// Once every slot of a full chunk is, the chunk is freed.
    pub fn release(&mut self, slot: usize) {
        let at = slot >> CHUNK_BITS;
        let chunk = self.chunk_mut(at);
        chunk.gone |= 1 << (slot % CHUNK);
        if chunk.objects.len() < CHUNK || chunk.gone != all_gone(CHUNK) {
            return;
        }
        let chunk = self.chunks[at].take().expect("a chunk in use");
        if self.removed.is_none() {
            // As a load's removed slot has it (`removed_slot`): it holds
            // no rider's place and no body.
            let mut object = chunk.objects[slot % CHUNK].clone();
            object.body = None;
            object.contained_by = None;
            self.removed = Some(Box::new(object));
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

    /// The slots of the chunks not freed, in index order. A freed chunk's
    /// slot is never written through this.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Object> + '_ {
        self.chunks
            .iter_mut()
            .flatten()
            .flat_map(|chunk| chunk.objects.iter_mut())
    }

    /// Two distinct slots at once.
    pub fn pair_mut(&mut self, a: usize, b: usize) -> (&mut Object, &mut Object) {
        assert_ne!(a, b, "pair_mut of one slot");
        let (low_slot, high_slot) = (a.min(b), a.max(b));
        let (low_at, high_at) = (low_slot >> CHUNK_BITS, high_slot >> CHUNK_BITS);
        self.chunk_mut(low_at);
        self.chunk_mut(high_at);
        let (first, second) = if low_at == high_at {
            let objects = &mut self.chunks[low_at]
                .as_mut()
                .expect("a chunk in use")
                .objects;
            let (low, high) = objects.split_at_mut(high_slot % CHUNK);
            (&mut low[low_slot % CHUNK], &mut high[0])
        } else {
            let (low, high) = self.chunks.split_at_mut(high_at);
            (
                &mut low[low_at].as_mut().expect("a chunk in use").objects[low_slot % CHUNK],
                &mut high[0].as_mut().expect("a chunk in use").objects[high_slot % CHUNK],
            )
        };
        if a < b {
            (first, second)
        } else {
            (second, first)
        }
    }

    /// The chunk, made again from the removed object if it was freed: a
    /// load fills it, or something writes to a freed slot.
    #[inline]
    fn chunk_mut(&mut self, at: usize) -> &mut Chunk {
        if self.chunks[at].is_none() {
            self.make_chunk(at);
        }
        match &mut self.chunks[at] {
            Some(chunk) => chunk,
            None => unreachable!("a chunk just made"),
        }
    }

    #[cold]
    #[inline(never)]
    fn make_chunk(&mut self, at: usize) {
        let removed = self
            .removed
            .as_deref()
            .expect("a freed chunk without a removed object");
        let count = CHUNK.min(self.len - at * CHUNK);
        self.chunks[at] = Some(Chunk {
            objects: vec![removed.clone(); count],
            gone: all_gone(count),
        });
    }

    #[cold]
    #[inline(never)]
    fn removed_object(&self) -> &Object {
        self.removed
            .as_deref()
            .expect("a freed chunk without a removed object")
    }
}

impl Index<usize> for ObjectSlots {
    type Output = Object;

    #[inline]
    fn index(&self, slot: usize) -> &Object {
        debug_assert!(slot < self.len, "slot {slot} of {}", self.len);
        match &self.chunks[slot >> CHUNK_BITS] {
            Some(chunk) => &chunk.objects[slot % CHUNK],
            None => self.removed_object(),
        }
    }
}

impl IndexMut<usize> for ObjectSlots {
    #[inline]
    fn index_mut(&mut self, slot: usize) -> &mut Object {
        &mut self.chunk_mut(slot >> CHUNK_BITS).objects[slot % CHUNK]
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
