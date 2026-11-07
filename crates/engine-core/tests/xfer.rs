//! The save/load framing and primitive widths from `Common/Xfer.h`,
//! `Xfer.cpp`, `XferSave.cpp` and `XferLoad.cpp`. Expected bytes are the
//! retail Win32 little-endian layout, not Rust's in-memory layout.
use iron_dunes_core::xfer::*;
use std::io::{self, Cursor};

fn save_with(write: impl FnOnce(&mut XferSave<Cursor<Vec<u8>>>) -> io::Result<()>) -> Vec<u8> {
    let mut xfer = XferSave::new(Cursor::new(Vec::new()));
    write(&mut xfer).unwrap();
    xfer.into_inner().into_inner()
}

#[test]
fn scalar_widths_are_exact_little_endian_without_padding() {
    let bytes = save_with(|xfer| {
        let mut byte = 0x7Fu8;
        xfer.xfer_unsigned_byte(&mut byte)?;
        let mut word = 0xBEEFu16;
        xfer.xfer_unsigned_short(&mut word)?;
        let mut short = -3i16;
        xfer.xfer_short(&mut short)?;
        let mut unsigned_int = 0x1234_5678u32;
        xfer.xfer_unsigned_int(&mut unsigned_int)?;
        let mut int = -2i32;
        xfer.xfer_int(&mut int)?;
        let mut int64 = -1i64;
        xfer.xfer_int64(&mut int64)?;
        let mut real = 1.5f32;
        xfer.xfer_real(&mut real)?;
        let mut boolean = true;
        xfer.xfer_bool(&mut boolean)
    });

    assert_eq!(
        bytes,
        [
            0x7F, // u8
            0xEF, 0xBE, // u16
            0xFD, 0xFF, // i16
            0x78, 0x56, 0x34, 0x12, // u32
            0xFE, 0xFF, 0xFF, 0xFF, // i32
            0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, // i64
            0x00, 0x00, 0xC0, 0x3F, // f32 1.5
            0x01, // bool
        ]
    );
    assert_eq!(bytes.len(), 1 + 2 + 2 + 4 + 4 + 8 + 4 + 1);
}

#[test]
fn ascii_strings_use_one_length_byte_and_truncate_at_nul() {
    let bytes = save_with(|xfer| {
        let mut text = b"ABC".to_vec();
        xfer.xfer_ascii_string(&mut text)
    });
    assert_eq!(bytes, [0x03, b'A', b'B', b'C']);

    let empty = save_with(|xfer| {
        let mut text = Vec::new();
        xfer.xfer_ascii_string(&mut text)
    });
    assert_eq!(empty, [0x00]);

    let mut cursor = Cursor::new(Vec::new());
    {
        let mut xfer = XferSave::new(&mut cursor);
        let mut text = vec![b'A'; 256];
        let error = xfer.xfer_ascii_string(&mut text).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        // The original checks the length before writing the header.
        assert_eq!(xfer.position().unwrap(), 0);
    }
    assert!(cursor.into_inner().is_empty());

    let mut value = vec![b'Z'];
    let mut load = XferLoad::new(Cursor::new(vec![0x03, b'A', 0x00, b'C']));
    load.xfer_ascii_string(&mut value).unwrap();
    assert_eq!(value, b"A");
    // All three payload bytes were consumed; only the first NUL's prefix is
    // kept, exactly as AsciiString::set terminates the C string.
    assert_eq!(load.position().unwrap(), 4);
}

#[test]
fn unicode_strings_use_one_unit_count_byte_and_truncate_at_zero() {
    let bytes = save_with(|xfer| {
        let mut text = vec![0x0041u16, 0x0042];
        xfer.xfer_unicode_string(&mut text)
    });
    assert_eq!(bytes, [0x02, 0x41, 0x00, 0x42, 0x00]);

    let mut cursor = Cursor::new(Vec::new());
    {
        let mut xfer = XferSave::new(&mut cursor);
        let mut text = vec![0x0041u16; 256];
        assert_eq!(
            xfer.xfer_unicode_string(&mut text).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(xfer.position().unwrap(), 0);
    }
    assert!(cursor.into_inner().is_empty());

    let mut value = vec![0xFFFFu16];
    let mut load = XferLoad::new(Cursor::new(vec![0x03, 0x41, 0x00, 0x00, 0x00, 0x42, 0x00]));
    load.xfer_unicode_string(&mut value).unwrap();
    assert_eq!(value, [0x0041]);
    assert_eq!(load.position().unwrap(), 7);
}

#[test]
fn composite_helpers_have_the_retail_sizes() {
    let mut xfer = XferSave::new(Cursor::new(Vec::new()));

    let mut coord3d = Coord3D::default();
    xfer.xfer_coord3d(&mut coord3d).unwrap();
    assert_eq!(xfer.position().unwrap(), 12);

    let mut icoord3d = ICoord3D::default();
    xfer.xfer_icoord3d(&mut icoord3d).unwrap();
    assert_eq!(xfer.position().unwrap(), 24);

    let mut region3d = Region3D::default();
    xfer.xfer_region3d(&mut region3d).unwrap();
    assert_eq!(xfer.position().unwrap(), 48);

    let mut iregion3d = IRegion3D::default();
    xfer.xfer_iregion3d(&mut iregion3d).unwrap();
    assert_eq!(xfer.position().unwrap(), 72);

    let mut coord2d = Coord2D::default();
    xfer.xfer_coord2d(&mut coord2d).unwrap();
    assert_eq!(xfer.position().unwrap(), 80);

    let mut icoord2d = ICoord2D::default();
    xfer.xfer_icoord2d(&mut icoord2d).unwrap();
    assert_eq!(xfer.position().unwrap(), 88);

    let mut region2d = Region2D::default();
    xfer.xfer_region2d(&mut region2d).unwrap();
    assert_eq!(xfer.position().unwrap(), 104);

    let mut iregion2d = IRegion2D::default();
    xfer.xfer_iregion2d(&mut iregion2d).unwrap();
    assert_eq!(xfer.position().unwrap(), 120);

    let mut range = RealRange::default();
    xfer.xfer_real_range(&mut range).unwrap();
    assert_eq!(xfer.position().unwrap(), 128);

    let mut rgb = RGBColor::default();
    xfer.xfer_rgb_color(&mut rgb).unwrap();
    assert_eq!(xfer.position().unwrap(), 140);

    let mut rgba_real = RGBAColorReal::default();
    xfer.xfer_rgba_color_real(&mut rgba_real).unwrap();
    assert_eq!(xfer.position().unwrap(), 156);

    let mut rgba_int = RGBAColorInt::default();
    xfer.xfer_rgba_color_int(&mut rgba_int).unwrap();
    assert_eq!(xfer.position().unwrap(), 172);

    let matrix_offset = xfer.position().unwrap();
    let mut matrix = Matrix3D::default();
    xfer.xfer_matrix3d(&mut matrix).unwrap();
    assert_eq!(xfer.position().unwrap(), 172 + 49);
    let bytes = xfer.into_inner().into_inner();
    assert_eq!(bytes[matrix_offset as usize], 1);
}

#[test]
fn object_and_drawable_ids_are_four_byte_little_endian_values() {
    let bytes = save_with(|xfer| {
        let mut object = 0x07FF_FFFF;
        xfer.xfer_object_id(&mut object)?;
        let mut drawable = 0;
        xfer.xfer_drawable_id(&mut drawable)
    });
    assert_eq!(bytes, [0xFF, 0xFF, 0xFF, 0x07, 0x00, 0x00, 0x00, 0x00]);
}

#[test]
fn blocks_backpatch_payload_sizes_and_nest() {
    let bytes = save_with(|xfer| {
        assert_eq!(xfer.begin_block()?, XFER_OK);
        let mut outer = [0x10, 0x11, 0x12, 0x13, 0x14];
        xfer.xfer_user(&mut outer)?;
        assert_eq!(xfer.begin_block()?, XFER_OK);
        let mut inner = [0x20, 0x21, 0x22];
        xfer.xfer_user(&mut inner)?;
        xfer.end_block()?;
        xfer.end_block()
    });

    assert_eq!(
        bytes,
        [
            0x0C, 0x00, 0x00, 0x00, // outer payload size 12
            0x10, 0x11, 0x12, 0x13, 0x14, // outer payload
            0x03, 0x00, 0x00, 0x00, // inner payload size 3
            0x20, 0x21, 0x22, // inner payload
        ]
    );

    let mut load = XferLoad::new(Cursor::new(bytes));
    assert_eq!(load.begin_block().unwrap(), 12);
    let mut outer = [0u8; 5];
    load.xfer_user(&mut outer).unwrap();
    assert_eq!(outer, [0x10, 0x11, 0x12, 0x13, 0x14]);
    assert_eq!(load.begin_block().unwrap(), 3);
    let mut inner = [0u8; 3];
    load.xfer_user(&mut inner).unwrap();
    assert_eq!(inner, [0x20, 0x21, 0x22]);
    let position = load.position().unwrap();
    load.end_block().unwrap();
    assert_eq!(load.position().unwrap(), position);
    load.end_block().unwrap();
    assert_eq!(load.position().unwrap(), position);
}

#[test]
fn skip_advances_and_rejects_negative_sizes() {
    let mut save = XferSave::new(Cursor::new(Vec::new()));
    save.skip(4).unwrap();
    let mut value = 0x7Fu8;
    save.xfer_unsigned_byte(&mut value).unwrap();
    assert_eq!(
        save.into_inner().into_inner(),
        [0x00, 0x00, 0x00, 0x00, 0x7F]
    );

    let mut load = XferLoad::new(Cursor::new(vec![1, 2, 3, 4, 5, 6]));
    let mut first = 0u8;
    load.xfer_unsigned_byte(&mut first).unwrap();
    load.skip(4).unwrap();
    let mut last = 0u8;
    load.xfer_unsigned_byte(&mut last).unwrap();
    assert_eq!((first, last), (1, 6));
    assert_eq!(load.position().unwrap(), 6);

    let mut save = XferSave::new(Cursor::new(Vec::new()));
    let before = save.position().unwrap();
    assert!(save.skip(-1).is_err());
    assert_eq!(save.position().unwrap(), before);

    let mut load = XferLoad::new(Cursor::new(vec![1, 2, 3]));
    let before = load.position().unwrap();
    assert!(load.skip(-1).is_err());
    assert_eq!(load.position().unwrap(), before);
}

#[test]
fn version_is_consumed_before_the_current_version_check() {
    let bytes = save_with(|xfer| {
        let mut version = 2;
        xfer.xfer_version(&mut version, 2)
    });
    assert_eq!(bytes, [0x02]);

    let mut version = 0;
    let mut load = XferLoad::new(Cursor::new(vec![0x03]));
    assert_eq!(
        load.xfer_version(&mut version, 2).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(version, 3);
    assert_eq!(load.position().unwrap(), 1);

    let mut version = 0;
    let mut load = XferLoad::new(Cursor::new(vec![0x01]));
    load.xfer_version(&mut version, 2).unwrap();
    assert_eq!(version, 1);

    // A save above the current version is also written first, then rejected.
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut save = XferSave::new(&mut cursor);
        let mut version = 3;
        assert!(save.xfer_version(&mut version, 2).is_err());
    }
    assert_eq!(cursor.into_inner(), [0x03]);
}

struct OneWord(u32);

impl Snapshot for OneWord {
    fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        xfer.xfer_unsigned_int(&mut self.0)
    }
}

struct Nested(OneWord);

impl Snapshot for Nested {
    fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        xfer.xfer_snapshot(&mut self.0)
    }
}

#[test]
fn snapshots_write_only_their_fields_and_nesting_adds_no_header() {
    let mut snapshot = OneWord(0x1122_3344);
    let bytes = save_with(|xfer| xfer.xfer_snapshot(&mut snapshot));
    assert_eq!(bytes, [0x44, 0x33, 0x22, 0x11]);
    assert_eq!(bytes.len(), 4);

    let mut loaded = OneWord(0);
    let mut load = XferLoad::new(Cursor::new(bytes.clone()));
    load.xfer_snapshot(&mut loaded).unwrap();
    assert_eq!(loaded.0, 0x1122_3344);

    let mut nested = Nested(OneWord(0x1122_3344));
    let nested_bytes = save_with(|xfer| xfer.xfer_snapshot(&mut nested));
    assert_eq!(nested_bytes, bytes);
}

#[test]
fn stl_lists_write_version_count_and_four_byte_entries() {
    let mut object_ids = vec![1u32, 2];
    let bytes = save_with(|xfer| xfer.xfer_stl_object_id_list(&mut object_ids));
    assert_eq!(
        bytes,
        [0x01, 0x02, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00]
    );

    let mut loaded_ids = Vec::new();
    let mut load = XferLoad::new(Cursor::new(bytes));
    load.xfer_object_id_list(&mut loaded_ids).unwrap();
    assert_eq!(loaded_ids, [1, 2]);

    let mut ints = vec![1i32, -1];
    let bytes = save_with(|xfer| xfer.xfer_stl_int_list(&mut ints));
    assert_eq!(
        bytes,
        [0x01, 0x02, 0x00, 0x01, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF,]
    );

    let mut loaded_ints = Vec::new();
    let mut load = XferLoad::new(Cursor::new(bytes));
    load.xfer_int_list(&mut loaded_ints).unwrap();
    assert_eq!(loaded_ints, [1, -1]);

    let mut vector = vec![1u32, 2];
    let vector_bytes = save_with(|xfer| xfer.xfer_stl_object_id_vector(&mut vector));
    assert_eq!(
        vector_bytes,
        [0x01, 0x02, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00]
    );
}

#[test]
fn bool_saves_zero_or_one_and_loads_any_nonzero_as_true() {
    let bytes = save_with(|xfer| {
        let mut value = false;
        xfer.xfer_bool(&mut value)?;
        let mut value = true;
        xfer.xfer_bool(&mut value)
    });
    assert_eq!(bytes, [0x00, 0x01]);

    // Retail reads the byte into a C++ bool: 2 is nonzero and therefore true.
    let mut value = false;
    let mut load = XferLoad::new(Cursor::new(vec![0x02]));
    load.xfer_bool(&mut value).unwrap();
    assert!(value);
    assert_eq!(load.position().unwrap(), 1);

    let mut value = true;
    let mut load = XferLoad::new(Cursor::new(vec![0x00]));
    load.xfer_bool(&mut value).unwrap();
    assert!(!value);
}

#[test]
fn options_are_a_bitset_and_modes_are_reported() {
    let mut save = XferSave::new(Cursor::new(Vec::new()));
    assert_eq!(save.mode(), XferMode::Save);
    assert_eq!(save.get_options(), XO_NONE);
    save.set_options(XO_NO_POST_PROCESSING);
    assert_eq!(save.get_options(), XO_NO_POST_PROCESSING);
    save.set_options(2);
    assert_eq!(save.get_options().bits(), 3);
    save.clear_options(XO_NO_POST_PROCESSING);
    assert_eq!(save.get_options().bits(), 2);

    let load = XferLoad::new(Cursor::new(Vec::new()));
    assert_eq!(load.mode(), XferMode::Load);
    assert_eq!(load.get_options(), XO_NONE);
}

#[test]
fn marker_labels_transfer_no_bytes() {
    let bytes = save_with(|xfer| xfer.xfer_marker_label(b"MARKER:Objects"));
    assert!(bytes.is_empty());

    let mut load = XferLoad::new(Cursor::new(vec![0x7F]));
    load.xfer_marker_label(b"MARKER:Objects").unwrap();
    assert_eq!(load.position().unwrap(), 0);
    let mut value = 0u8;
    load.xfer_unsigned_byte(&mut value).unwrap();
    assert_eq!(value, 0x7F);
}
