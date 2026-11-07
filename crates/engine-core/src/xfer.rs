// Based on EA's Xfer.h, Xfer.cpp, XferSave.cpp and XferLoad.cpp;
// see reference/checkouts/ea/GeneralsMD/Code/GameEngine/Include/Common/Xfer.h
// and reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/Common/System/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The save/load half of the engine's `Xfer` system.
//!
//! `XferSave` and `XferLoad` write and read the retail Win32 field widths from
//! `Lib/BaseType.h:124-135`: `Real`/`Int`/`UnsignedInt` are four bytes,
//! `Short`/`UnsignedShort` two, `Byte`/`UnsignedByte`/`Bool` one and `Int64`
//! eight. Every value is little-endian and written field by field, so Rust
//! struct padding never reaches the file. The composite layout follows
//! `Xfer.cpp:215-347`, `Xfer.cpp:842-867` and the STL helpers in
//! `Xfer.cpp:369-562`; the disk framing follows `XferSave.cpp:165-358` and
//! `XferLoad.cpp:121-259`.
//!
//! `XferLoad::xferSnapshot` in the original (`XferLoad.cpp:174-192`) also
//! queues the snapshot for `loadPostProcess`. That registry belongs to
//! `GameState`, which is not part of this crate yet, so the snapshot is only
//! asked to transfer its fields here; a container that owns the game state
//! must schedule post-processing. The bytes are unaffected.
//!
//! One malformed-input behaviour is deliberately safer than retail: a
//! negative [`Xfer::skip`] is rejected instead of seeking backwards.
//! `XferLoad::skip` only asserts that in debug builds
//! (`XferLoad.cpp:154-169`); `XferSave::skip` has no such assertion
//! (`XferSave.cpp:257-268`). Save-side strings above 255 units are rejected
//! before the length byte, matching retail's unconditional check
//! (`XferSave.cpp:292-337`), so the cursor is left where it was. Retail's
//! `Bool` is a one-byte C++ `bool`; loading any nonzero byte yields `true`,
//! which is recorded here rather than narrowed to 0/1.
use std::io::{self, Read, Seek, SeekFrom, Write};

/// `XferVersion` (`Xfer.h:53`): an `UnsignedByte`.
pub type XferVersion = u8;

/// Retail `Byte` (`BaseType.h:130`): a signed one-byte value.
pub type Byte = i8;
/// Retail `UnsignedByte` (`BaseType.h:129`).
pub type UnsignedByte = u8;
/// Retail `Int` (`BaseType.h:125`).
pub type Int = i32;
/// Retail `Int64` (`BaseType.h:134`).
pub type Int64 = i64;
/// Retail `UnsignedInt` (`BaseType.h:126`).
pub type UnsignedInt = u32;
/// Retail `Short` (`BaseType.h:128`).
pub type Short = i16;
/// Retail `UnsignedShort` (`BaseType.h:127`).
pub type UnsignedShort = u16;
/// Retail `Real` (`BaseType.h:124`).
pub type Real = f32;

/// `typedef Int XferBlockSize` (`Xfer.h:107`).
pub type XferBlockSize = Int;
/// The port's byte-vector representation of `AsciiString`.
pub type AsciiString = Vec<u8>;
/// The port's UTF-16-unit representation of `UnicodeString`.
pub type UnicodeString = Vec<u16>;

/// `typedef Int Color` (`Xfer.h:45`).
pub type Color = Int;
/// A four-byte `ObjectID` enum (`GameType.h:41-45`, `Xfer.cpp:351-356`).
pub type ObjectID = u32;
/// A four-byte `DrawableID` enum (`GameType.h:47-52`, `Xfer.cpp:360-365`).
pub type DrawableID = u32;
/// The port's usual spelling of [`ObjectID`].
pub type ObjectId = ObjectID;
/// The port's usual spelling of [`DrawableID`].
pub type DrawableId = DrawableID;

/// `INVALID_ID` (`GameType.h:43`).
pub const INVALID_ID: ObjectID = 0;
/// `INVALID_DRAWABLE_ID` (`GameType.h:50`).
pub const INVALID_DRAWABLE_ID: DrawableID = 0;
/// `XFER_OK` (`Xfer.h:74`), returned by the save-side `beginBlock`.
pub const XFER_OK: Int = 1;

/// `XferMode` (`Xfer.h:57-66`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum XferMode {
    Invalid = 0,
    Save = 1,
    Load = 2,
    Crc = 3,
}

impl XferMode {
    pub const XFER_INVALID: Self = Self::Invalid;
    pub const XFER_SAVE: Self = Self::Save;
    pub const XFER_LOAD: Self = Self::Load;
    pub const XFER_CRC: Self = Self::Crc;
}

/// `XFER_INVALID` (`Xfer.h:59`).
pub const XFER_INVALID: XferMode = XferMode::Invalid;
/// `XFER_SAVE` (`Xfer.h:61`).
pub const XFER_SAVE: XferMode = XferMode::Save;
/// `XFER_LOAD` (`Xfer.h:62`).
pub const XFER_LOAD: XferMode = XferMode::Load;
/// `XFER_CRC` (`Xfer.h:63`).
pub const XFER_CRC: XferMode = XferMode::Crc;

/// `XferOptions` (`Xfer.h:98-104`). The original stores a bit set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct XferOptions(pub UnsignedInt);

impl XferOptions {
    pub const NONE: Self = Self(0);
    pub const NO_POST_PROCESSING: Self = Self(1);
    pub const XO_NO_POST_PROCESSING: Self = Self(1);
    pub const ALL: Self = Self(UnsignedInt::MAX);
    pub const XO_ALL: Self = Self(UnsignedInt::MAX);

    pub const fn bits(self) -> UnsignedInt {
        self.0
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl std::ops::BitOr for XferOptions {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl std::ops::BitAnd for XferOptions {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self {
        Self(self.0 & rhs.0)
    }
}

impl std::ops::Not for XferOptions {
    type Output = Self;

    fn not(self) -> Self {
        Self(!self.0)
    }
}

impl From<u32> for XferOptions {
    fn from(value: u32) -> Self {
        Self(value)
    }
}

impl From<XferOptions> for u32 {
    fn from(value: XferOptions) -> Self {
        value.0
    }
}

impl PartialEq<u32> for XferOptions {
    fn eq(&self, other: &u32) -> bool {
        self.0 == *other
    }
}

impl PartialEq<XferOptions> for u32 {
    fn eq(&self, other: &XferOptions) -> bool {
        *self == other.0
    }
}

/// `XO_NONE` (`Xfer.h:100`).
pub const XO_NONE: XferOptions = XferOptions::NONE;
/// `XO_NO_POST_PROCESSING` (`Xfer.h:101`).
pub const XO_NO_POST_PROCESSING: XferOptions = XferOptions::NO_POST_PROCESSING;
/// `XO_ALL` (`Xfer.h:103`).
pub const XO_ALL: XferOptions = XferOptions::ALL;

/// `Coord3D`: three `Real`s (`Xfer.cpp:215-222`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Coord3D {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

/// `ICoord3D`: three `Int`s (`Xfer.cpp:226-233`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ICoord3D {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

/// `Region3D`: two `Coord3D`s (`Xfer.cpp:237-243`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Region3D {
    pub lo: Coord3D,
    pub hi: Coord3D,
}

/// `IRegion3D`: two `ICoord3D`s (`Xfer.cpp:247-253`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IRegion3D {
    pub lo: ICoord3D,
    pub hi: ICoord3D,
}

/// `Coord2D`: two `Real`s (`Xfer.cpp:257-263`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Coord2D {
    pub x: f32,
    pub y: f32,
}

/// `ICoord2D`: two `Int`s (`Xfer.cpp:267-273`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ICoord2D {
    pub x: i32,
    pub y: i32,
}

/// `Region2D`: two `Coord2D`s (`Xfer.cpp:277-283`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Region2D {
    pub lo: Coord2D,
    pub hi: Coord2D,
}

/// `IRegion2D`: two `ICoord2D`s (`Xfer.cpp:287-293`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IRegion2D {
    pub lo: ICoord2D,
    pub hi: ICoord2D,
}

/// `RealRange`: two `Real`s (`Xfer.cpp:297-303`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RealRange {
    pub lo: f32,
    pub hi: f32,
}

/// `RGBColor`: three `Real`s (`Xfer.cpp:316-323`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RGBColor {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
}

/// `RGBAColorReal`: four `Real`s (`Xfer.cpp:327-335`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RGBAColorReal {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    pub alpha: f32,
}

/// `RGBAColorInt`: four `UnsignedInt`s (`Xfer.cpp:339-347`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RGBAColorInt {
    pub red: u32,
    pub green: u32,
    pub blue: u32,
    pub alpha: u32,
}

/// `Matrix3D`: three `Vector4` rows (`Xfer.cpp:842-867`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix3D(pub [[f32; 4]; 3]);

impl Matrix3D {
    pub const IDENTITY: Self = Self([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);
}

impl Default for Matrix3D {
    fn default() -> Self {
        Self([[0.0; 4]; 3])
    }
}

/// A `Snapshot` (`Snapshot.h:44-64`): the transferable part of a game
/// subsystem.
pub trait Snapshot {
    /// Run the save, load or CRC transfer selected by `xfer`.
    fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()>;
}

/// The common `Xfer` interface (`Xfer.h:111-187`).
///
/// Every scalar helper takes the value by mutable reference so a snapshot can
/// use the same call while saving and loading, as the original does with
/// pointers. Save implementations overwrite the file with the value; load
/// implementations overwrite the value with the file's bytes.
pub trait Xfer {
    fn mode(&self) -> XferMode;
    fn options(&self) -> XferOptions;

    /// `getOptions` (`Xfer.h:125`).
    fn get_options(&self) -> XferOptions {
        self.options()
    }

    /// `setOptions` (`Xfer.h:123`): bitwise OR.
    fn set_options(&mut self, options: XferOptions);

    /// `clearOptions` (`Xfer.h:124`): clear the given bits.
    fn clear_options(&mut self, options: XferOptions);

    /// `beginBlock` (`XferSave.cpp:165-203`, `XferLoad.cpp:121-141`).
    ///
    /// Saving writes a four-byte placeholder and returns [`XFER_OK`].
    /// Loading reads the four-byte payload size and returns it.
    fn begin_block(&mut self) -> io::Result<Int>;

    /// `endBlock` (`XferSave.cpp:210-252`, `XferLoad.cpp:146-149`).
    fn end_block(&mut self) -> io::Result<()>;

    /// `skip` (`XferSave.cpp:257-268`, `XferLoad.cpp:154-169`).
    fn skip(&mut self, data_size: Int) -> io::Result<()>;

    /// The raw transfer behind `xferImplementation`.
    fn xfer_user(&mut self, data: &mut [u8]) -> io::Result<()>;

    /// `xferSnapshot` (`XferSave.cpp:273-287`, `XferLoad.cpp:174-192`).
    fn xfer_snapshot(&mut self, snapshot: &mut dyn Snapshot) -> io::Result<()>;

    /// `xferVersion` (`Xfer.cpp:84-99`). The version is transferred before it
    /// is checked, so a bad save or load still consumes one byte.
    fn xfer_version(
        &mut self,
        version: &mut XferVersion,
        current_version: XferVersion,
    ) -> io::Result<()> {
        self.xfer_unsigned_byte(version)?;
        if *version > current_version {
            return Err(invalid_data(format!(
                "xfer version {version} is above the current version {current_version}"
            )));
        }
        Ok(())
    }

    /// `xferByte` (`Xfer.cpp:75-80`).
    fn xfer_byte(&mut self, data: &mut Byte) -> io::Result<()> {
        let mut bytes = [0u8; 1];
        let saving = self.mode() == XferMode::Save;
        if saving {
            bytes[0] = *data as u8;
        }
        self.xfer_user(&mut bytes)?;
        if !saving {
            *data = bytes[0] as i8;
        }
        Ok(())
    }

    /// `xferUnsignedByte` (`Xfer.cpp:103-108`).
    fn xfer_unsigned_byte(&mut self, data: &mut UnsignedByte) -> io::Result<()> {
        let mut bytes = [0u8; 1];
        let saving = self.mode() == XferMode::Save;
        if saving {
            bytes[0] = *data;
        }
        self.xfer_user(&mut bytes)?;
        if !saving {
            *data = bytes[0];
        }
        Ok(())
    }

    /// `xferBool` (`Xfer.cpp:112-117`). C++ `Bool` is one byte.
    ///
    /// Retail writes 0/1. On load any nonzero byte becomes `true`, matching
    /// the C++ read into a `bool` rather than rejecting other values.
    fn xfer_bool(&mut self, data: &mut bool) -> io::Result<()> {
        let mut bytes = [0u8; 1];
        let saving = self.mode() == XferMode::Save;
        if saving {
            bytes[0] = u8::from(*data);
        }
        self.xfer_user(&mut bytes)?;
        if !saving {
            *data = bytes[0] != 0;
        }
        Ok(())
    }

    /// `xferInt` (`Xfer.cpp:121-126`).
    fn xfer_int(&mut self, data: &mut Int) -> io::Result<()> {
        let mut bytes = [0u8; 4];
        let saving = self.mode() == XferMode::Save;
        if saving {
            bytes = data.to_le_bytes();
        }
        self.xfer_user(&mut bytes)?;
        if !saving {
            *data = Int::from_le_bytes(bytes);
        }
        Ok(())
    }

    /// `xferInt64` (`Xfer.cpp:130-135`).
    fn xfer_int64(&mut self, data: &mut Int64) -> io::Result<()> {
        let mut bytes = [0u8; 8];
        let saving = self.mode() == XferMode::Save;
        if saving {
            bytes = data.to_le_bytes();
        }
        self.xfer_user(&mut bytes)?;
        if !saving {
            *data = Int64::from_le_bytes(bytes);
        }
        Ok(())
    }

    /// `xferUnsignedInt` (`Xfer.cpp:139-144`).
    fn xfer_unsigned_int(&mut self, data: &mut UnsignedInt) -> io::Result<()> {
        let mut bytes = [0u8; 4];
        let saving = self.mode() == XferMode::Save;
        if saving {
            bytes = data.to_le_bytes();
        }
        self.xfer_user(&mut bytes)?;
        if !saving {
            *data = UnsignedInt::from_le_bytes(bytes);
        }
        Ok(())
    }

    /// `xferShort` (`Xfer.cpp:148-153`).
    fn xfer_short(&mut self, data: &mut Short) -> io::Result<()> {
        let mut bytes = [0u8; 2];
        let saving = self.mode() == XferMode::Save;
        if saving {
            bytes = data.to_le_bytes();
        }
        self.xfer_user(&mut bytes)?;
        if !saving {
            *data = Short::from_le_bytes(bytes);
        }
        Ok(())
    }

    /// `xferUnsignedShort` (`Xfer.cpp:157-162`).
    fn xfer_unsigned_short(&mut self, data: &mut UnsignedShort) -> io::Result<()> {
        let mut bytes = [0u8; 2];
        let saving = self.mode() == XferMode::Save;
        if saving {
            bytes = data.to_le_bytes();
        }
        self.xfer_user(&mut bytes)?;
        if !saving {
            *data = UnsignedShort::from_le_bytes(bytes);
        }
        Ok(())
    }

    /// `xferReal` (`Xfer.cpp:166-171`): the float's IEEE-754 bit pattern.
    fn xfer_real(&mut self, data: &mut Real) -> io::Result<()> {
        let mut bits = 0u32;
        let saving = self.mode() == XferMode::Save;
        if saving {
            bits = data.to_bits();
        }
        let mut bytes = bits.to_le_bytes();
        self.xfer_user(&mut bytes)?;
        if !saving {
            *data = Real::from_bits(u32::from_le_bytes(bytes));
        }
        Ok(())
    }

    /// Rust-sized spelling of [`Xfer::xfer_byte`].
    fn xfer_i8(&mut self, data: &mut i8) -> io::Result<()> {
        self.xfer_byte(data)
    }

    /// Rust-sized spelling of [`Xfer::xfer_unsigned_byte`].
    fn xfer_u8(&mut self, data: &mut u8) -> io::Result<()> {
        self.xfer_unsigned_byte(data)
    }

    /// Rust-sized spelling of [`Xfer::xfer_short`].
    fn xfer_i16(&mut self, data: &mut i16) -> io::Result<()> {
        self.xfer_short(data)
    }

    /// Rust-sized spelling of [`Xfer::xfer_unsigned_short`].
    fn xfer_u16(&mut self, data: &mut u16) -> io::Result<()> {
        self.xfer_unsigned_short(data)
    }

    /// Rust-sized spelling of [`Xfer::xfer_int`].
    fn xfer_i32(&mut self, data: &mut i32) -> io::Result<()> {
        self.xfer_int(data)
    }

    /// Rust-sized spelling of [`Xfer::xfer_unsigned_int`].
    fn xfer_u32(&mut self, data: &mut u32) -> io::Result<()> {
        self.xfer_unsigned_int(data)
    }

    /// Rust-sized spelling of [`Xfer::xfer_int64`].
    fn xfer_i64(&mut self, data: &mut i64) -> io::Result<()> {
        self.xfer_int64(data)
    }

    /// Rust-sized spelling of [`Xfer::xfer_real`].
    fn xfer_f32(&mut self, data: &mut f32) -> io::Result<()> {
        self.xfer_real(data)
    }

    /// `XferSave::xferAsciiString` (`XferSave.cpp:292-312`) and
    /// `XferLoad::xferAsciiString` (`XferLoad.cpp:197-215`).
    ///
    /// Saving writes one length byte (at most 255) then the bytes, without a
    /// NUL. Loading reads the length and bytes, then keeps only the prefix
    /// before the first NUL, like `AsciiString::set`.
    fn xfer_ascii_string(&mut self, data: &mut Vec<u8>) -> io::Result<()> {
        if self.mode() == XferMode::Save {
            if data.len() > usize::from(u8::MAX) {
                return Err(invalid_input(
                    "xfer ascii string is longer than the 255-byte length header",
                ));
            }
            let mut len = data.len() as u8;
            self.xfer_unsigned_byte(&mut len)?;
            if !data.is_empty() {
                self.xfer_user(data)?;
            }
        } else {
            let mut len = 0u8;
            self.xfer_unsigned_byte(&mut len)?;
            let mut bytes = vec![0u8; usize::from(len)];
            self.xfer_user(&mut bytes)?;
            let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            data.clear();
            data.extend_from_slice(&bytes[..end]);
        }
        Ok(())
    }

    /// `XferSave::xferUnicodeString` (`XferSave.cpp:317-337`) and
    /// `XferLoad::xferUnicodeString` (`XferLoad.cpp:220-238`).
    ///
    /// One byte counts UTF-16LE units, then the units follow. Loading stops at
    /// the first zero unit, like `UnicodeString::set`.
    fn xfer_unicode_string(&mut self, data: &mut Vec<u16>) -> io::Result<()> {
        if self.mode() == XferMode::Save {
            if data.len() > usize::from(u8::MAX) {
                return Err(invalid_input(
                    "xfer unicode string is longer than the 255-unit length header",
                ));
            }
            let mut len = data.len() as u8;
            self.xfer_unsigned_byte(&mut len)?;
            if !data.is_empty() {
                let mut bytes = Vec::with_capacity(data.len() * 2);
                for unit in data.iter() {
                    bytes.extend_from_slice(&unit.to_le_bytes());
                }
                self.xfer_user(&mut bytes)?;
            }
        } else {
            let mut len = 0u8;
            self.xfer_unsigned_byte(&mut len)?;
            let mut bytes = vec![0u8; usize::from(len) * 2];
            self.xfer_user(&mut bytes)?;
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect();
            let end = units
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(units.len());
            data.clear();
            data.extend_from_slice(&units[..end]);
        }
        Ok(())
    }

    /// `Xfer::xferCoord3D` (`Xfer.cpp:215-222`).
    fn xfer_coord3d(&mut self, data: &mut Coord3D) -> io::Result<()> {
        self.xfer_real(&mut data.x)?;
        self.xfer_real(&mut data.y)?;
        self.xfer_real(&mut data.z)
    }

    /// `Xfer::xferICoord3D` (`Xfer.cpp:226-233`).
    fn xfer_icoord3d(&mut self, data: &mut ICoord3D) -> io::Result<()> {
        self.xfer_int(&mut data.x)?;
        self.xfer_int(&mut data.y)?;
        self.xfer_int(&mut data.z)
    }

    /// `Xfer::xferRegion3D` (`Xfer.cpp:237-243`).
    fn xfer_region3d(&mut self, data: &mut Region3D) -> io::Result<()> {
        self.xfer_coord3d(&mut data.lo)?;
        self.xfer_coord3d(&mut data.hi)
    }

    /// `Xfer::xferIRegion3D` (`Xfer.cpp:247-253`).
    fn xfer_iregion3d(&mut self, data: &mut IRegion3D) -> io::Result<()> {
        self.xfer_icoord3d(&mut data.lo)?;
        self.xfer_icoord3d(&mut data.hi)
    }

    /// `Xfer::xferCoord2D` (`Xfer.cpp:257-263`).
    fn xfer_coord2d(&mut self, data: &mut Coord2D) -> io::Result<()> {
        self.xfer_real(&mut data.x)?;
        self.xfer_real(&mut data.y)
    }

    /// `Xfer::xferICoord2D` (`Xfer.cpp:267-273`).
    fn xfer_icoord2d(&mut self, data: &mut ICoord2D) -> io::Result<()> {
        self.xfer_int(&mut data.x)?;
        self.xfer_int(&mut data.y)
    }

    /// `Xfer::xferRegion2D` (`Xfer.cpp:277-283`).
    fn xfer_region2d(&mut self, data: &mut Region2D) -> io::Result<()> {
        self.xfer_coord2d(&mut data.lo)?;
        self.xfer_coord2d(&mut data.hi)
    }

    /// `Xfer::xferIRegion2D` (`Xfer.cpp:287-293`).
    fn xfer_iregion2d(&mut self, data: &mut IRegion2D) -> io::Result<()> {
        self.xfer_icoord2d(&mut data.lo)?;
        self.xfer_icoord2d(&mut data.hi)
    }

    /// `Xfer::xferRealRange` (`Xfer.cpp:297-303`).
    fn xfer_real_range(&mut self, data: &mut RealRange) -> io::Result<()> {
        self.xfer_real(&mut data.lo)?;
        self.xfer_real(&mut data.hi)
    }

    /// `Xfer::xferColor` (`Xfer.cpp:307-312`).
    fn xfer_color(&mut self, data: &mut Color) -> io::Result<()> {
        self.xfer_int(data)
    }

    /// `Xfer::xferRGBColor` (`Xfer.cpp:316-323`).
    fn xfer_rgb_color(&mut self, data: &mut RGBColor) -> io::Result<()> {
        self.xfer_real(&mut data.red)?;
        self.xfer_real(&mut data.green)?;
        self.xfer_real(&mut data.blue)
    }

    /// `Xfer::xferRGBAColorReal` (`Xfer.cpp:327-335`).
    fn xfer_rgba_color_real(&mut self, data: &mut RGBAColorReal) -> io::Result<()> {
        self.xfer_real(&mut data.red)?;
        self.xfer_real(&mut data.green)?;
        self.xfer_real(&mut data.blue)?;
        self.xfer_real(&mut data.alpha)
    }

    /// `Xfer::xferRGBAColorInt` (`Xfer.cpp:339-347`).
    fn xfer_rgba_color_int(&mut self, data: &mut RGBAColorInt) -> io::Result<()> {
        self.xfer_unsigned_int(&mut data.red)?;
        self.xfer_unsigned_int(&mut data.green)?;
        self.xfer_unsigned_int(&mut data.blue)?;
        self.xfer_unsigned_int(&mut data.alpha)
    }

    /// `Xfer::xferObjectID` (`Xfer.cpp:351-356`).
    fn xfer_object_id(&mut self, data: &mut ObjectID) -> io::Result<()> {
        self.xfer_unsigned_int(data)
    }

    /// `Xfer::xferDrawableID` (`Xfer.cpp:360-365`).
    fn xfer_drawable_id(&mut self, data: &mut DrawableID) -> io::Result<()> {
        self.xfer_unsigned_int(data)
    }

    /// `Xfer::xferSTLObjectIDVector` (`Xfer.cpp:369-428`).
    fn xfer_stl_object_id_vector(&mut self, data: &mut Vec<ObjectID>) -> io::Result<()> {
        let mut version: XferVersion = 1;
        self.xfer_version(&mut version, 1)?;
        let mut count = data.len() as u16;
        self.xfer_unsigned_short(&mut count)?;
        if self.mode() == XferMode::Save {
            for id in data.iter_mut() {
                self.xfer_object_id(id)?;
            }
        } else {
            if !data.is_empty() {
                return Err(invalid_input(
                    "xfer ObjectID vector should be empty before loading",
                ));
            }
            for _ in 0..count {
                let mut id = INVALID_ID;
                self.xfer_object_id(&mut id)?;
                data.push(id);
            }
        }
        Ok(())
    }

    /// `Xfer::xferSTLObjectIDList` (`Xfer.cpp:435-496`). The Rust port uses a
    /// `Vec`; the disk layout is identical to the vector helper.
    fn xfer_stl_object_id_list(&mut self, data: &mut Vec<ObjectID>) -> io::Result<()> {
        let mut version: XferVersion = 1;
        self.xfer_version(&mut version, 1)?;
        let mut count = data.len() as u16;
        self.xfer_unsigned_short(&mut count)?;
        if self.mode() == XferMode::Save {
            for id in data.iter_mut() {
                self.xfer_object_id(id)?;
            }
        } else {
            if !data.is_empty() {
                return Err(invalid_input(
                    "xfer ObjectID list should be empty before loading",
                ));
            }
            for _ in 0..count {
                let mut id = INVALID_ID;
                self.xfer_object_id(&mut id)?;
                data.push(id);
            }
        }
        Ok(())
    }

    /// `Xfer::xferSTLIntList` (`Xfer.cpp:500-562`).
    fn xfer_stl_int_list(&mut self, data: &mut Vec<Int>) -> io::Result<()> {
        let mut version: XferVersion = 1;
        self.xfer_version(&mut version, 1)?;
        let mut count = data.len() as u16;
        self.xfer_unsigned_short(&mut count)?;
        if self.mode() == XferMode::Save {
            for value in data.iter_mut() {
                self.xfer_int(value)?;
            }
        } else {
            if !data.is_empty() {
                return Err(invalid_input(
                    "xfer Int list should be empty before loading",
                ));
            }
            for _ in 0..count {
                let mut value = 0;
                self.xfer_int(&mut value)?;
                data.push(value);
            }
        }
        Ok(())
    }

    /// `Xfer::xferSTLObjectIDVector`, named without the `STL` prefix.
    fn xfer_object_id_vector(&mut self, data: &mut Vec<ObjectID>) -> io::Result<()> {
        self.xfer_stl_object_id_vector(data)
    }

    /// `Xfer::xferSTLObjectIDList`, named without the `STL` prefix.
    fn xfer_object_id_list(&mut self, data: &mut Vec<ObjectID>) -> io::Result<()> {
        self.xfer_stl_object_id_list(data)
    }

    /// `Xfer::xferSTLIntList`, named without the `STL` prefix.
    fn xfer_int_list(&mut self, data: &mut Vec<Int>) -> io::Result<()> {
        self.xfer_stl_int_list(data)
    }

    /// `Xfer::xferMatrix3D` (`Xfer.cpp:842-867`): version 1 then twelve
    /// `Real`s in row-major order.
    fn xfer_matrix3d(&mut self, data: &mut Matrix3D) -> io::Result<()> {
        let mut version: XferVersion = 1;
        self.xfer_version(&mut version, 1)?;
        for row in &mut data.0 {
            for value in row {
                self.xfer_real(value)?;
            }
        }
        Ok(())
    }

    /// `Xfer::xferMarkerLabel` (`Xfer.cpp:200-202`): the label is only for
    /// readability and transfers no bytes in either direction.
    fn xfer_marker_label(&mut self, _label: &[u8]) -> io::Result<()> {
        Ok(())
    }
}

fn invalid_input(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

fn invalid_data(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// `XferSave` (`XferSave.h:48-73`): writes to a `Write + Seek` stream.
pub struct XferSave<W: Write + Seek> {
    writer: W,
    block_stack: Vec<u64>,
    options: XferOptions,
}

impl<W: Write + Seek> XferSave<W> {
    pub fn new(writer: W) -> Self {
        Self {
            writer,
            block_stack: Vec::new(),
            options: XferOptions::NONE,
        }
    }

    pub fn from_writer(writer: W) -> Self {
        Self::new(writer)
    }

    pub fn into_inner(self) -> W {
        self.writer
    }

    pub fn get_ref(&self) -> &W {
        &self.writer
    }

    pub fn get_mut(&mut self) -> &mut W {
        &mut self.writer
    }

    /// The underlying stream's current byte position.
    pub fn position(&mut self) -> io::Result<u64> {
        self.writer.stream_position()
    }
}

impl<W: Write + Seek + Default> Default for XferSave<W> {
    fn default() -> Self {
        Self::new(W::default())
    }
}

impl<W: Write + Seek> Xfer for XferSave<W> {
    fn mode(&self) -> XferMode {
        XferMode::Save
    }

    fn options(&self) -> XferOptions {
        self.options
    }

    fn set_options(&mut self, options: XferOptions) {
        self.options.0 |= options.0;
    }

    fn clear_options(&mut self, options: XferOptions) {
        self.options.0 &= !options.0;
    }

    fn begin_block(&mut self) -> io::Result<Int> {
        let file_pos = self.writer.stream_position()?;
        self.writer.write_all(&0i32.to_le_bytes())?;
        self.block_stack.push(file_pos);
        Ok(XFER_OK)
    }

    fn end_block(&mut self) -> io::Result<()> {
        let file_pos = self
            .block_stack
            .pop()
            .ok_or_else(|| invalid_input("xfer end block called without a matching begin block"))?;
        let current_pos = self.writer.stream_position()?;
        let payload_size = current_pos
            .checked_sub(file_pos + 4)
            .ok_or_else(|| invalid_data("xfer block ended before its size field"))?;
        let block_size = i32::try_from(payload_size)
            .map_err(|_| invalid_data("xfer block is larger than an Int"))?;
        self.writer.seek(SeekFrom::Start(file_pos))?;
        let write_result = self.writer.write_all(&block_size.to_le_bytes());
        let restore_result = self.writer.seek(SeekFrom::Start(current_pos));
        write_result?;
        restore_result?;
        Ok(())
    }

    fn skip(&mut self, data_size: Int) -> io::Result<()> {
        if data_size < 0 {
            return Err(invalid_input("xfer skip size must not be negative"));
        }
        self.writer.seek(SeekFrom::Current(i64::from(data_size)))?;
        Ok(())
    }

    fn xfer_user(&mut self, data: &mut [u8]) -> io::Result<()> {
        self.writer.write_all(data)
    }

    fn xfer_snapshot(&mut self, snapshot: &mut dyn Snapshot) -> io::Result<()> {
        snapshot.xfer(self)
    }
}

/// `XferLoad` (`XferLoad.h:46-70`): reads from a `Read + Seek` stream.
pub struct XferLoad<R: Read + Seek> {
    reader: R,
    options: XferOptions,
}

impl<R: Read + Seek> XferLoad<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader,
            options: XferOptions::NONE,
        }
    }

    pub fn from_reader(reader: R) -> Self {
        Self::new(reader)
    }

    pub fn into_inner(self) -> R {
        self.reader
    }

    pub fn get_ref(&self) -> &R {
        &self.reader
    }

    pub fn get_mut(&mut self) -> &mut R {
        &mut self.reader
    }

    /// The underlying stream's current byte position.
    pub fn position(&mut self) -> io::Result<u64> {
        self.reader.stream_position()
    }
}

impl<R: Read + Seek + Default> Default for XferLoad<R> {
    fn default() -> Self {
        Self::new(R::default())
    }
}

impl<R: Read + Seek> Xfer for XferLoad<R> {
    fn mode(&self) -> XferMode {
        XferMode::Load
    }

    fn options(&self) -> XferOptions {
        self.options
    }

    fn set_options(&mut self, options: XferOptions) {
        self.options.0 |= options.0;
    }

    fn clear_options(&mut self, options: XferOptions) {
        self.options.0 &= !options.0;
    }

    fn begin_block(&mut self) -> io::Result<Int> {
        let mut bytes = [0u8; 4];
        self.reader.read_exact(&mut bytes)?;
        Ok(Int::from_le_bytes(bytes))
    }

    fn end_block(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn skip(&mut self, data_size: Int) -> io::Result<()> {
        if data_size < 0 {
            return Err(invalid_input("xfer skip size must not be negative"));
        }
        self.reader.seek(SeekFrom::Current(i64::from(data_size)))?;
        Ok(())
    }

    fn xfer_user(&mut self, data: &mut [u8]) -> io::Result<()> {
        self.reader.read_exact(data)
    }

    fn xfer_snapshot(&mut self, snapshot: &mut dyn Snapshot) -> io::Result<()> {
        snapshot.xfer(self)
    }
}

/// Generate inherent forwarding methods so callers do not have to import
/// [`Xfer`] merely to use the concrete save or load stream.
macro_rules! inherent_xfer_methods {
    ($ty:ident, $param:ident, $($bound:tt)+) => {
        impl<$param: $($bound)+> $ty<$param> {
            pub fn mode(&self) -> XferMode {
                <Self as Xfer>::mode(self)
            }

            pub fn get_xfer_mode(&self) -> XferMode {
                <Self as Xfer>::mode(self)
            }

            pub fn options(&self) -> XferOptions {
                <Self as Xfer>::options(self)
            }

            pub fn get_options(&self) -> XferOptions {
                <Self as Xfer>::get_options(self)
            }

            pub fn set_options(&mut self, options: impl Into<XferOptions>) {
                <Self as Xfer>::set_options(self, options.into());
            }

            pub fn clear_options(&mut self, options: impl Into<XferOptions>) {
                <Self as Xfer>::clear_options(self, options.into());
            }

            pub fn begin_block(&mut self) -> io::Result<Int> {
                <Self as Xfer>::begin_block(self)
            }

            pub fn end_block(&mut self) -> io::Result<()> {
                <Self as Xfer>::end_block(self)
            }

            pub fn skip(&mut self, data_size: Int) -> io::Result<()> {
                <Self as Xfer>::skip(self, data_size)
            }

            pub fn xfer_user(&mut self, data: &mut [u8]) -> io::Result<()> {
                <Self as Xfer>::xfer_user(self, data)
            }

            pub fn xfer_snapshot(&mut self, snapshot: &mut dyn Snapshot) -> io::Result<()> {
                <Self as Xfer>::xfer_snapshot(self, snapshot)
            }

            pub fn xfer_version(
                &mut self,
                version: &mut XferVersion,
                current_version: XferVersion,
            ) -> io::Result<()> {
                <Self as Xfer>::xfer_version(self, version, current_version)
            }

            pub fn xfer_byte(&mut self, data: &mut Byte) -> io::Result<()> {
                <Self as Xfer>::xfer_byte(self, data)
            }

            pub fn xfer_unsigned_byte(&mut self, data: &mut UnsignedByte) -> io::Result<()> {
                <Self as Xfer>::xfer_unsigned_byte(self, data)
            }

            pub fn xfer_bool(&mut self, data: &mut bool) -> io::Result<()> {
                <Self as Xfer>::xfer_bool(self, data)
            }

            pub fn xfer_int(&mut self, data: &mut Int) -> io::Result<()> {
                <Self as Xfer>::xfer_int(self, data)
            }

            pub fn xfer_int64(&mut self, data: &mut Int64) -> io::Result<()> {
                <Self as Xfer>::xfer_int64(self, data)
            }

            pub fn xfer_unsigned_int(&mut self, data: &mut UnsignedInt) -> io::Result<()> {
                <Self as Xfer>::xfer_unsigned_int(self, data)
            }

            pub fn xfer_short(&mut self, data: &mut Short) -> io::Result<()> {
                <Self as Xfer>::xfer_short(self, data)
            }

            pub fn xfer_unsigned_short(&mut self, data: &mut UnsignedShort) -> io::Result<()> {
                <Self as Xfer>::xfer_unsigned_short(self, data)
            }

            pub fn xfer_real(&mut self, data: &mut Real) -> io::Result<()> {
                <Self as Xfer>::xfer_real(self, data)
            }

            pub fn xfer_i8(&mut self, data: &mut i8) -> io::Result<()> {
                <Self as Xfer>::xfer_i8(self, data)
            }

            pub fn xfer_u8(&mut self, data: &mut u8) -> io::Result<()> {
                <Self as Xfer>::xfer_u8(self, data)
            }

            pub fn xfer_i16(&mut self, data: &mut i16) -> io::Result<()> {
                <Self as Xfer>::xfer_i16(self, data)
            }

            pub fn xfer_u16(&mut self, data: &mut u16) -> io::Result<()> {
                <Self as Xfer>::xfer_u16(self, data)
            }

            pub fn xfer_i32(&mut self, data: &mut i32) -> io::Result<()> {
                <Self as Xfer>::xfer_i32(self, data)
            }

            pub fn xfer_u32(&mut self, data: &mut u32) -> io::Result<()> {
                <Self as Xfer>::xfer_u32(self, data)
            }

            pub fn xfer_i64(&mut self, data: &mut i64) -> io::Result<()> {
                <Self as Xfer>::xfer_i64(self, data)
            }

            pub fn xfer_f32(&mut self, data: &mut f32) -> io::Result<()> {
                <Self as Xfer>::xfer_f32(self, data)
            }

            pub fn xfer_ascii_string(&mut self, data: &mut Vec<u8>) -> io::Result<()> {
                <Self as Xfer>::xfer_ascii_string(self, data)
            }

            pub fn xfer_unicode_string(&mut self, data: &mut Vec<u16>) -> io::Result<()> {
                <Self as Xfer>::xfer_unicode_string(self, data)
            }

            pub fn xfer_coord3d(&mut self, data: &mut Coord3D) -> io::Result<()> {
                <Self as Xfer>::xfer_coord3d(self, data)
            }

            pub fn xfer_icoord3d(&mut self, data: &mut ICoord3D) -> io::Result<()> {
                <Self as Xfer>::xfer_icoord3d(self, data)
            }

            pub fn xfer_region3d(&mut self, data: &mut Region3D) -> io::Result<()> {
                <Self as Xfer>::xfer_region3d(self, data)
            }

            pub fn xfer_iregion3d(&mut self, data: &mut IRegion3D) -> io::Result<()> {
                <Self as Xfer>::xfer_iregion3d(self, data)
            }

            pub fn xfer_coord2d(&mut self, data: &mut Coord2D) -> io::Result<()> {
                <Self as Xfer>::xfer_coord2d(self, data)
            }

            pub fn xfer_icoord2d(&mut self, data: &mut ICoord2D) -> io::Result<()> {
                <Self as Xfer>::xfer_icoord2d(self, data)
            }

            pub fn xfer_region2d(&mut self, data: &mut Region2D) -> io::Result<()> {
                <Self as Xfer>::xfer_region2d(self, data)
            }

            pub fn xfer_iregion2d(&mut self, data: &mut IRegion2D) -> io::Result<()> {
                <Self as Xfer>::xfer_iregion2d(self, data)
            }

            pub fn xfer_real_range(&mut self, data: &mut RealRange) -> io::Result<()> {
                <Self as Xfer>::xfer_real_range(self, data)
            }

            pub fn xfer_color(&mut self, data: &mut Color) -> io::Result<()> {
                <Self as Xfer>::xfer_color(self, data)
            }

            pub fn xfer_rgb_color(&mut self, data: &mut RGBColor) -> io::Result<()> {
                <Self as Xfer>::xfer_rgb_color(self, data)
            }

            pub fn xfer_rgba_color_real(&mut self, data: &mut RGBAColorReal) -> io::Result<()> {
                <Self as Xfer>::xfer_rgba_color_real(self, data)
            }

            pub fn xfer_rgba_color_int(&mut self, data: &mut RGBAColorInt) -> io::Result<()> {
                <Self as Xfer>::xfer_rgba_color_int(self, data)
            }

            pub fn xfer_object_id(&mut self, data: &mut ObjectID) -> io::Result<()> {
                <Self as Xfer>::xfer_object_id(self, data)
            }

            pub fn xfer_drawable_id(&mut self, data: &mut DrawableID) -> io::Result<()> {
                <Self as Xfer>::xfer_drawable_id(self, data)
            }

            pub fn xfer_stl_object_id_vector(
                &mut self,
                data: &mut Vec<ObjectID>,
            ) -> io::Result<()> {
                <Self as Xfer>::xfer_stl_object_id_vector(self, data)
            }

            pub fn xfer_stl_object_id_list(
                &mut self,
                data: &mut Vec<ObjectID>,
            ) -> io::Result<()> {
                <Self as Xfer>::xfer_stl_object_id_list(self, data)
            }

            pub fn xfer_stl_int_list(&mut self, data: &mut Vec<Int>) -> io::Result<()> {
                <Self as Xfer>::xfer_stl_int_list(self, data)
            }

            pub fn xfer_object_id_vector(&mut self, data: &mut Vec<ObjectID>) -> io::Result<()> {
                <Self as Xfer>::xfer_object_id_vector(self, data)
            }

            pub fn xfer_object_id_list(&mut self, data: &mut Vec<ObjectID>) -> io::Result<()> {
                <Self as Xfer>::xfer_object_id_list(self, data)
            }

            pub fn xfer_int_list(&mut self, data: &mut Vec<Int>) -> io::Result<()> {
                <Self as Xfer>::xfer_int_list(self, data)
            }

            pub fn xfer_matrix3d(&mut self, data: &mut Matrix3D) -> io::Result<()> {
                <Self as Xfer>::xfer_matrix3d(self, data)
            }

            pub fn xfer_marker_label(&mut self, label: &[u8]) -> io::Result<()> {
                <Self as Xfer>::xfer_marker_label(self, label)
            }
        }
    };
}

inherent_xfer_methods!(XferSave, W, Write + Seek);
inherent_xfer_methods!(XferLoad, R, Read + Seek);
