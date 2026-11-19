//! A fast unkeyed hash for the lookup tables the simulation reads every
//! frame.
//!
//! Port-only. `std`'s default `RandomState` is keyed SipHash, built to
//! resist hash flooding, which tables keyed by template names and object
//! IDs never meet. A table whose order the game could observe would
//! already differ from run to run under `RandomState`, so changing the
//! hash changes no game result.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// FNV-1a, 64 bits.
#[derive(Debug, Clone, Copy)]
pub struct Fnv1a(u64);

impl Default for Fnv1a {
    #[inline]
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Hasher for Fnv1a {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

/// The [`Fnv1a`] builder.
pub type FastState = BuildHasherDefault<Fnv1a>;
/// A `HashMap` with the [`Fnv1a`] hash.
pub type FastHashMap<K, V> = HashMap<K, V, FastState>;
/// A `HashSet` with the [`Fnv1a`] hash.
pub type FastHashSet<K> = HashSet<K, FastState>;
