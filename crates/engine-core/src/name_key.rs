// Derived from EA's NameKeyGenerator.cpp. Copyright 2025 Electronic Arts Inc.
// Original copyright (c) 2001-2003 Electronic Arts Inc.
// Modified Rust version, 2026. GPL v3 or later, with upstream additional terms.
// See LICENSE.md and reference/name_key.json for terms and exact provenance.

/// `NameKeyType`: a small integer handed out in order of first use. Zero is
/// `NAMEKEY_INVALID`. Because ids depend on the order names are first seen,
/// that order is observable state (for example in saves and CRCs).
pub type NameKey = u32;

pub const NAMEKEY_INVALID: NameKey = 0;

/// `NameKeyGenerator::SOCKET_COUNT`.
const SOCKET_COUNT: usize = 45007;

/// `NameKeyGenerator`. Names hash into buckets; a new name goes to the front
/// of its bucket. Case-sensitive and case-insensitive lookups share buckets
/// but hash differently, so mixing them follows the original exactly.
#[derive(Clone)]
pub struct NameKeyGenerator {
    /// Each bucket's names, oldest first; the original searches newest first.
    sockets: Vec<Vec<(Vec<u8>, NameKey)>>,
    next_id: u32,
    /// Where each key's entry sits, `(socket, index)`, by key minus one:
    /// keys are handed out from 1 in steps of one, so this finds the entry
    /// [`Self::key_to_name`] would otherwise search every socket for.
    by_key: Vec<(u32, u32)>,
}

impl Default for NameKeyGenerator {
    fn default() -> Self {
        Self::new()
    }
}

/// The original strings are C strings and end at the first NUL.
fn c_str(name: &[u8]) -> &[u8] {
    &name[..name.iter().position(|&b| b == 0).unwrap_or(name.len())]
}

fn hash(name: &[u8], lowercase: bool) -> usize {
    let hash = name.iter().fold(0u32, |hash, &byte| {
        let byte = if lowercase {
            byte.to_ascii_lowercase()
        } else {
            byte
        };
        (hash << 5).wrapping_add(hash).wrapping_add(u32::from(byte))
    });
    hash as usize % SOCKET_COUNT
}

impl NameKeyGenerator {
    /// After `init()`: the first new name receives key 1.
    pub fn new() -> Self {
        Self {
            sockets: vec![Vec::new(); SOCKET_COUNT],
            next_id: 1,
            by_key: Vec::new(),
        }
    }

    /// Every name as its bucket holds it, bucket by bucket, oldest first
    /// within each: with [`Self::next_id`], what [`Self::from_entries`]
    /// restores the generator from exactly, for a game's snapshot.
    pub fn entries(&self) -> Vec<(u32, Vec<u8>, NameKey)> {
        self.sockets
            .iter()
            .enumerate()
            .flat_map(|(socket, names)| {
                names
                    .iter()
                    .map(move |(name, key)| (socket as u32, name.clone(), *key))
            })
            .collect()
    }

    /// The generator [`Self::entries`] and [`Self::next_id`] describe;
    /// `None` for a bucket out of range.
    pub fn from_entries(entries: Vec<(u32, Vec<u8>, NameKey)>, next_id: u32) -> Option<Self> {
        let mut generator = Self::new();
        for (socket, name, key) in entries {
            generator
                .sockets
                .get_mut(socket as usize)?
                .push((name, key));
        }
        generator.next_id = next_id;
        Some(generator)
    }

    /// The key the next new name will receive (`m_nextID`).
    pub fn next_id(&self) -> u32 {
        self.next_id
    }

    fn lookup_or_insert(&mut self, name: &[u8], lowercase: bool) -> NameKey {
        let name = c_str(name);
        let bucket = hash(name, lowercase);
        let socket = &mut self.sockets[bucket];
        let found = socket.iter().rev().find(|(existing, _)| {
            if lowercase {
                existing.eq_ignore_ascii_case(name)
            } else {
                existing.as_slice() == name
            }
        });
        if let Some(&(_, key)) = found {
            return key;
        }
        let key = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        if key as usize == self.by_key.len() + 1 {
            self.by_key.push((bucket as u32, socket.len() as u32));
        }
        socket.push((name.to_vec(), key));
        key
    }

    /// `nameToKey`: exact, case-sensitive names.
    pub fn name_to_key(&mut self, name: &[u8]) -> NameKey {
        self.lookup_or_insert(name, false)
    }

    /// `nameToLowercaseKey`: the original hashes the lowercased name but
    /// stores the name as given, and matches any entry in that bucket equal
    /// ignoring ASCII case.
    pub fn name_to_lowercase_key(&mut self, name: &[u8]) -> NameKey {
        self.lookup_or_insert(name, true)
    }

    /// `keyToName`: the name first registered for `key`, if any.
    pub fn key_to_name(&self, key: NameKey) -> Option<&[u8]> {
        if let Some(&(socket, index)) = (key as usize)
            .checked_sub(1)
            .and_then(|i| self.by_key.get(i))
        {
            let (name, held) = &self.sockets[socket as usize][index as usize];
            if *held == key {
                return Some(name.as_slice());
            }
        }
        self.sockets
            .iter()
            .flatten()
            .find(|(_, existing)| *existing == key)
            .map(|(name, _)| name.as_slice())
    }

    /// Write every key in allocation order as `NameKey <id> <name>`, the
    /// format the retail `createNameKey` trace uses. Reading the ids back
    /// through [`Self::key_to_name`] makes this free unless a caller asks
    /// for it, so ordinary runs do not keep a second copy of every name.
    pub fn write_key_sequence(&self, out: &mut impl std::io::Write) -> std::io::Result<()> {
        for key in 1..self.next_id {
            if let Some(name) = self.key_to_name(key) {
                writeln!(out, "NameKey {key} {}", String::from_utf8_lossy(name))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_follow_first_use_and_mix_case_rules_like_the_original() {
        let mut keys = NameKeyGenerator::new();
        assert_eq!(keys.name_to_key(b"Armor"), 1);
        assert_eq!(keys.name_to_key(b"armor"), 2);
        assert_eq!(keys.name_to_key(b"Armor\0ignored"), 1);
        // "ARMOR" lowercased hashes like "armor", which is in that bucket.
        assert_eq!(keys.name_to_lowercase_key(b"ARMOR"), 2);
        // A lowercase lookup stores "Weapon" in the "weapon" bucket, where an
        // exact lookup never looks; an exact "weapon" looks there but differs.
        assert_eq!(keys.name_to_lowercase_key(b"Weapon"), 3);
        assert_eq!(keys.name_to_key(b"Weapon"), 4);
        assert_eq!(keys.name_to_key(b"weapon"), 5);
        assert_eq!(keys.name_to_lowercase_key(b"WEAPON"), 5);
        assert_eq!(keys.next_id(), 6);
        assert_eq!(keys.key_to_name(3), Some(b"Weapon".as_slice()));
        assert_eq!(keys.key_to_name(99), None);
    }
}

#[cfg(test)]
mod key_index_tests {
    use super::*;

    /// `keyToName` through the key index answers as a search of every
    /// socket does, for mixed-case lookups, repeats and unknown keys.
    #[test]
    fn indexed_key_to_name_matches_searching_every_socket() {
        let mut keys = NameKeyGenerator::new();
        for i in 0..5000u32 {
            let name = format!("Name{}_{}", i % 1700, i % 3);
            if i % 2 == 0 {
                keys.name_to_key(name.as_bytes());
            } else {
                keys.name_to_lowercase_key(name.to_uppercase().as_bytes());
            }
        }
        for key in 0..keys.next_id() + 5 {
            let searched = keys
                .sockets
                .iter()
                .flatten()
                .find(|(_, existing)| *existing == key)
                .map(|(name, _)| name.as_slice());
            assert_eq!(keys.key_to_name(key), searched, "key {key}");
        }
    }
}
