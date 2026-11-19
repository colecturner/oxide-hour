// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The port's own layout of its values, for the snapshot's port blocks:
//! each value field by field, in the order its type names them.
//!
//! A struct's layout (`sx_struct!`) names every one of its fields (the
//! destructuring has no `..`), so a field added to the type without a
//! layout does not compile. An enum (`sx_enum!`) is its variant's tag as
//! a byte, then the variant's fields.
use crate::art::Matrix3D;
use crate::object_xfer::invalid;
use iron_dunes_core::xfer::{Xfer, XferMode};
use iron_dunes_data::fields::Coord3D;
use std::io;

/// A value in the port's own layout.
pub(crate) trait Sx {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()>;
}

/// A value a load writes over: what an enum variant's fields start as
/// before they are read.
pub(crate) trait Blank {
    fn blank() -> Self;
}

macro_rules! sx_prim {
    ($($t:ty => $f:ident, $zero:expr;)*) => {$(
        impl Sx for $t {
            fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
                x.$f(self)
            }
        }
        impl Blank for $t {
            fn blank() -> Self {
                $zero
            }
        }
    )*};
}

sx_prim! {
    bool => xfer_bool, false;
    u8 => xfer_unsigned_byte, 0;
    i8 => xfer_byte, 0;
    u16 => xfer_unsigned_short, 0;
    i16 => xfer_short, 0;
    u32 => xfer_unsigned_int, 0;
    i32 => xfer_int, 0;
    i64 => xfer_int64, 0;
    f32 => xfer_real, 0.0;
}

impl Sx for usize {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        let mut v = u32::try_from(*self).map_err(|_| invalid("an index past 32 bits"))?;
        x.xfer_unsigned_int(&mut v)?;
        *self = v as usize;
        Ok(())
    }
}

impl Blank for usize {
    fn blank() -> Self {
        0
    }
}

impl Sx for u128 {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        let mut halves = [(*self >> 64) as u64 as i64, *self as u64 as i64];
        for h in &mut halves {
            x.xfer_int64(h)?;
        }
        *self = (u128::from(halves[0] as u64) << 64) | u128::from(halves[1] as u64);
        Ok(())
    }
}

impl Blank for u128 {
    fn blank() -> Self {
        0
    }
}

impl<T: Sx + Blank> Sx for Option<T> {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        let mut some = self.is_some();
        x.xfer_bool(&mut some)?;
        if !some {
            *self = None;
            return Ok(());
        }
        self.get_or_insert_with(T::blank).sx(x)
    }
}

impl<T> Blank for Option<T> {
    fn blank() -> Self {
        None
    }
}

impl<T: Sx + Blank> Sx for Vec<T> {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        let mut count = u32::try_from(self.len()).map_err(|_| invalid("too long a list"))?;
        x.xfer_unsigned_int(&mut count)?;
        if x.mode() == XferMode::Load {
            self.clear();
            self.resize_with(count as usize, T::blank);
        }
        for v in self.iter_mut() {
            v.sx(x)?;
        }
        Ok(())
    }
}

impl<T> Blank for Vec<T> {
    fn blank() -> Self {
        Vec::new()
    }
}

impl<T: Sx> Sx for Box<T> {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        (**self).sx(x)
    }
}

impl<T: Blank> Blank for Box<T> {
    fn blank() -> Self {
        Box::new(T::blank())
    }
}

impl<T: Sx, const N: usize> Sx for [T; N] {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        for v in self.iter_mut() {
            v.sx(x)?;
        }
        Ok(())
    }
}

impl<T: Blank, const N: usize> Blank for [T; N] {
    fn blank() -> Self {
        std::array::from_fn(|_| T::blank())
    }
}

impl<A: Sx, B: Sx> Sx for (A, B) {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        self.0.sx(x)?;
        self.1.sx(x)
    }
}

impl<A: Blank, B: Blank> Blank for (A, B) {
    fn blank() -> Self {
        (A::blank(), B::blank())
    }
}

impl<A: Sx, B: Sx, C: Sx> Sx for (A, B, C) {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        self.0.sx(x)?;
        self.1.sx(x)?;
        self.2.sx(x)
    }
}

impl<A: Blank, B: Blank, C: Blank> Blank for (A, B, C) {
    fn blank() -> Self {
        (A::blank(), B::blank(), C::blank())
    }
}

impl Sx for Coord3D {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        x.xfer_real(&mut self.x)?;
        x.xfer_real(&mut self.y)?;
        x.xfer_real(&mut self.z)
    }
}

impl Blank for Coord3D {
    fn blank() -> Self {
        Coord3D::default()
    }
}

impl Sx for Matrix3D {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        self.0.sx(x)
    }
}

impl Blank for Matrix3D {
    fn blank() -> Self {
        Matrix3D([[0.0; 4]; 3])
    }
}

impl Sx for String {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        let mut bytes = std::mem::take(self).into_bytes();
        bytes.sx(x)?;
        *self = String::from_utf8(bytes).map_err(|_| invalid("a string not UTF-8"))?;
        Ok(())
    }
}

impl Blank for String {
    fn blank() -> Self {
        String::new()
    }
}

impl<T: Sx + Blank> Sx for std::collections::VecDeque<T> {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        let mut v: Vec<T> = std::mem::take(self).into();
        v.sx(x)?;
        *self = v.into();
        Ok(())
    }
}

impl<T> Blank for std::collections::VecDeque<T> {
    fn blank() -> Self {
        Default::default()
    }
}

/// A set in its order.
impl<T: Sx + Blank + Ord> Sx for std::collections::BTreeSet<T> {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        let mut v: Vec<T> = std::mem::take(self).into_iter().collect();
        v.sx(x)?;
        *self = v.into_iter().collect();
        Ok(())
    }
}

impl<T> Blank for std::collections::BTreeSet<T> {
    fn blank() -> Self {
        Default::default()
    }
}

/// A map in its keys' order.
impl<K: Sx + Blank + Ord, V: Sx + Blank> Sx for std::collections::BTreeMap<K, V> {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        let mut v: Vec<(K, V)> = std::mem::take(self).into_iter().collect();
        v.sx(x)?;
        *self = v.into_iter().collect();
        Ok(())
    }
}

impl<K, V> Blank for std::collections::BTreeMap<K, V> {
    fn blank() -> Self {
        Default::default()
    }
}

/// A hash map in its keys' order: its own order is no part of the game.
impl<K, V, S> Sx for std::collections::HashMap<K, V, S>
where
    K: Sx + Blank + Ord + std::hash::Hash,
    V: Sx + Blank,
    S: std::hash::BuildHasher + Default,
{
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        let mut v: Vec<(K, V)> = std::mem::take(self).into_iter().collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v.sx(x)?;
        *self = v.into_iter().collect();
        Ok(())
    }
}

impl<K, V, S: Default> Blank for std::collections::HashMap<K, V, S> {
    fn blank() -> Self {
        Default::default()
    }
}

impl<T: Sx + Copy> Sx for std::cell::Cell<T> {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        self.get_mut().sx(x)
    }
}

impl<T: Blank> Blank for std::cell::Cell<T> {
    fn blank() -> Self {
        std::cell::Cell::new(T::blank())
    }
}

/// A struct's layout: every field in order.
macro_rules! sx_struct {
    ($t:ty { $($f:ident),* $(,)? }) => {
        impl $crate::sx::Sx for $t {
            fn sx(&mut self, x: &mut dyn iron_dunes_core::xfer::Xfer) -> std::io::Result<()> {
                let Self { $($f),* } = self;
                $( $crate::sx::Sx::sx($f, x)?; )*
                Ok(())
            }
        }
        impl $crate::sx::Blank for $t {
            fn blank() -> Self {
                Self { $($f: $crate::sx::Blank::blank()),* }
            }
        }
    };
}

/// An enum's layout: the variant's tag as a byte, then its fields, each
/// named (a tuple variant's by index). The first variant, tag 0, is the
/// blank one.
macro_rules! sx_enum {
    ($t:ty { $($tag:literal => $v:ident { $($f:tt : $b:ident),* $(,)? }),+ $(,)? }) => {
        impl $crate::sx::Sx for $t {
            #[allow(unused_variables)]
            fn sx(&mut self, x: &mut dyn iron_dunes_core::xfer::Xfer) -> std::io::Result<()> {
                let mut tag: u8 = match self { $( Self::$v { .. } => $tag, )+ };
                x.xfer_unsigned_byte(&mut tag)?;
                if x.mode() == iron_dunes_core::xfer::XferMode::Load {
                    let current: u8 = match self { $( Self::$v { .. } => $tag, )+ };
                    if current != tag {
                        *self = match tag {
                            $( $tag => Self::$v { $($f: $crate::sx::Blank::blank()),* }, )+
                            _ => return Err($crate::object_xfer::invalid(format!(
                                "{} variant {tag}", stringify!($t)
                            ))),
                        };
                    }
                }
                match self {
                    $( Self::$v { $($f: $b),* } => { $( $crate::sx::Sx::sx($b, x)?; )* } )+
                }
                Ok(())
            }
        }
        impl $crate::sx::Blank for $t {
            #[allow(unreachable_patterns)]
            fn blank() -> Self {
                match 0u8 {
                    $( $tag => Self::$v { $($f: $crate::sx::Blank::blank()),* }, )+
                    _ => unreachable!(),
                }
            }
        }
    };
}

pub(crate) use {sx_enum, sx_struct};

/// A field the original keeps but never saves and the simulation never
/// reads (a client-only "already played" flag): not in the save, blank
/// after a load, and never unequal in a state comparison.
#[derive(Debug, Clone, Copy, Default)]
pub struct Unsaved<T>(pub T);

impl<T> PartialEq for Unsaved<T> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl<T> Sx for Unsaved<T> {
    fn sx(&mut self, _: &mut dyn Xfer) -> io::Result<()> {
        Ok(())
    }
}

impl<T: Default> Blank for Unsaved<T> {
    fn blank() -> Self {
        Self(T::default())
    }
}
