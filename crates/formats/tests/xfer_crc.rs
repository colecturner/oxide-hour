//! The snapshot primitive layer of `XferCRC`: each helper is one C++
//! `xferByte`/`xferUnsignedShort`/... call, so its width and transfer
//! boundaries determine the digest. Expected values were derived from
//! `reference/ea-XferCRC.cpp:98-177`, `reference/ea-BaseType.h:124,134`, and
//! the base `Xfer::xferAsciiString` that `XferCRC` inherits.

use oxide_hour_formats::ini::XferCrc;

fn digest(transfer: impl FnOnce(&mut XferCrc)) -> u32 {
    let mut crc = XferCrc::new();
    transfer(&mut crc);
    crc.crc()
}

#[test]
fn primitives_match_the_original_transfer_widths() {
    assert_eq!(digest(|crc| crc.xfer_u32(0x1234_5678)), 0x1234_5678);
    assert_eq!(digest(|crc| crc.xfer_u16(0x1234)), 0x3412_0000);
    assert_eq!(digest(|crc| crc.xfer_u8(0x12)), 0x1200_0000);
    assert_eq!(digest(|crc| crc.xfer_i32(-2)), 0xFFFF_FFFE);
    assert_eq!(digest(|crc| crc.xfer_f32(1.0)), 0x3F80_0000);
    assert_eq!(digest(|crc| crc.xfer_bool(true)), 0x0100_0000);
    assert_eq!(digest(|crc| crc.xfer_bool(false)), 0);
    // Int64 is eight bytes: two four-byte words, then the final byte swap.
    assert_eq!(
        digest(|crc| crc.xfer_i64(0x0123_4567_89AB_CDEF)),
        0x147A_E046
    );
}

#[test]
fn ascii_string_is_one_bytes_only_transfer() {
    // `Xfer::xferAsciiString` passes the string bytes to
    // `xferImplementation`; `XferCRC` does not override it. Two bytes take
    // the 1-3 trailing-byte path and add 0x4241 before the final swap.
    assert_eq!(digest(|crc| crc.xfer_ascii_string(b"AB")), 0x4142_0000);

    // The helper is exactly the raw transfer, with no `UnsignedShort` length
    // in front; the deep-CRC save layout would change the digest.
    let mut raw = XferCrc::new();
    raw.xfer(b"AB");
    assert_eq!(digest(|crc| crc.xfer_ascii_string(b"AB")), raw.crc());
    let mut deep = XferCrc::new();
    deep.xfer(&2u16.to_le_bytes());
    deep.xfer(b"AB");
    assert_ne!(digest(|crc| crc.xfer_ascii_string(b"AB")), deep.crc());

    // `xferImplementation` returns for a zero size, so an empty string adds
    // nothing.
    assert_eq!(digest(|crc| crc.xfer_ascii_string(b"")), 0);

    // Three bytes exercise the trailing-byte path; four are one whole word.
    assert_eq!(digest(|crc| crc.xfer_ascii_string(b"ABC")), 0x4142_4300);
    assert_eq!(digest(|crc| crc.xfer_ascii_string(b"ABCD")), 0x4443_4241);
}

#[test]
fn primitives_keep_each_transfer_boundary() {
    // A four-byte word remains a word and the byte remains a trailing byte.
    let split = digest(|crc| {
        crc.xfer_u32(0x0102_0304);
        crc.xfer_u8(0x05);
    });
    let mut raw = XferCrc::new();
    raw.xfer(&0x0102_0304u32.to_le_bytes());
    raw.xfer(&[0x05]);
    assert_eq!(split, raw.crc());
    assert_eq!(split, 0x0704_0608);

    // The byte is not zero-padded into another four-byte word.
    assert_ne!(split, digest(|crc| crc.xfer_u32(0x0102_0304)));
    let padded = digest(|crc| {
        crc.xfer_u32(0x0102_0304);
        crc.xfer_u32(0x05);
    });
    assert_ne!(split, padded);

    // Adjacent one-byte transfers stay one byte each instead of merging into
    // a two-byte `xferUnsignedShort`.
    let bytes = digest(|crc| {
        crc.xfer_u8(0x12);
        crc.xfer_u8(0x34);
    });
    assert_eq!(bytes, 0x5800_0000);
    assert_ne!(bytes, digest(|crc| crc.xfer_u16(0x3412)));
}

#[test]
fn ascii_string_has_no_length_header_or_length_limit() {
    // The base transfer has no length field, so a string longer than the
    // deep-CRC header size is one transfer rather than rejected or truncated.
    let value = vec![b'A'; usize::from(u16::MAX) + 1];
    let mut raw = XferCrc::new();
    raw.xfer(&value);
    assert_eq!(digest(|crc| crc.xfer_ascii_string(&value)), raw.crc());
}
