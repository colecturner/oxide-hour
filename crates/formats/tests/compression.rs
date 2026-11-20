use oxide_hour_formats::big::Archive;
use oxide_hour_formats::compression::{
    declared_size, decompress, detect, read_chunk_file, refpack_decode, Compression,
};
use oxide_hour_formats::inflate::{adler32, zlib_decode};
use oxide_hour_formats::vfs::find_archives;
use std::io::{self, ErrorKind};
use std::path::Path;

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn hex(text: &str) -> Vec<u8> {
    if text == "-" {
        return Vec::new();
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn fixtures() -> impl Iterator<Item = (&'static str, Vec<u8>, usize, usize, u64)> {
    include_str!("fixtures/refpack.txt").lines().map(|row| {
        let fields: Vec<_> = row.split_whitespace().collect();
        assert_eq!(fields.len(), 5, "{row}");
        (
            fields[0],
            hex(fields[1]),
            fields[2].parse().unwrap(),
            fields[3].parse().unwrap(),
            u64::from_str_radix(fields[4], 16).unwrap(),
        )
    })
}

fn wrap(tag: &[u8; 4], declared: i32, body: &[u8]) -> Vec<u8> {
    let mut data = tag.to_vec();
    data.extend_from_slice(&declared.to_le_bytes());
    data.extend_from_slice(body);
    data
}

#[test]
fn refpack_matches_both_upstream_cpp_decoders() {
    let mut count = 0;
    for (name, stream, size, consumed, hash) in fixtures() {
        let (out, used) = refpack_decode(&stream).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(out.len(), size, "{name}");
        assert_eq!(used, consumed, "{name}");
        assert_eq!(fnv(&out), hash, "{name}");
        count += 1;
    }
    assert_eq!(count, 22);
}

#[test]
fn malformed_refpack_is_an_error_never_a_panic() {
    for (name, stream, ..) in fixtures() {
        for end in 0..stream.len() {
            assert!(
                refpack_decode(&stream[..end]).is_err(),
                "{name} prefix {end}"
            );
        }
    }
    let cases: [(&[u8], &str); 4] = [
        // Short-form copy at distance 1 with no output yet.
        (&[0x10, 0xfb, 0, 0, 3, 0x00, 0x00, 0xfc], "precedes"),
        // Four literals into a two-byte output.
        (&[0x10, 0xfb, 0, 0, 2, 0xe0, 1, 2, 3, 4, 0xfc], "exceeds"),
        // End of stream after one of two declared bytes.
        (&[0x10, 0xfb, 0, 0, 2, 0xfd, 9], "ended"),
        (&[0x90, 0xfb, 0xff, 0xff, 0xff, 0xff, 0xfc], "limit"),
    ];
    for (stream, message) in cases {
        let error = refpack_decode(stream).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert!(error.to_string().contains(message), "{error}");
    }
}

#[test]
fn wrapper_header_identifies_type_and_size() {
    assert_eq!(detect(b"EAR\0\x09\0\0\0"), Some(Compression::RefPack));
    assert_eq!(detect(b"EAR\0\x09\0\0"), None);
    assert_eq!(detect(b"ZL7\0\0\0\0\0"), Some(Compression::Zlib(7)));
    assert_eq!(detect(b"ZL0\0\0\0\0\0"), None);
    assert_eq!(detect(b"NOX\0\0\0\0\0"), Some(Compression::NoxLzh));
    assert_eq!(detect(b"EAB\0\0\0\0\0"), Some(Compression::BTree));
    assert_eq!(detect(b"EAH\0\0\0\0\0"), Some(Compression::Huffman));
    assert_eq!(detect(b"CkMp\0\0\0\0"), None);
    assert_eq!(declared_size(b"EAR\0\x0a\x01\0\0"), Some(266));
    assert_eq!(declared_size(b"EAR\0\xff\xff\xff\xff"), Some(-1));
}

#[test]
fn chunk_files_follow_cached_file_input_stream() {
    let (_, stream, size, ..) = fixtures().find(|f| f.0 == "header-10fb").unwrap();
    let (decoded, _) = refpack_decode(&stream).unwrap();
    let packed = wrap(b"EAR\0", size as i32, &stream);
    assert_eq!(decompress(&packed).unwrap(), decoded);
    assert_eq!(read_chunk_file(packed).unwrap(), decoded);

    // Raw data, and compressed data the original would reject, stay as read.
    for kept in [
        b"CkMp raw map data".to_vec(),
        b"EAR\0".to_vec(),
        wrap(b"EAR\0", size as i32 + 1, &stream),
        wrap(b"EAR\0", size as i32, &stream[..stream.len() - 1]),
    ] {
        assert_eq!(read_chunk_file(kept.clone()).unwrap(), kept);
    }

    // A truncated zlib stream fails like `z_uncompress`, so the bytes are kept.
    let zlib = wrap(b"ZL5\0", 9, &[0x78, 0x9c]);
    assert_eq!(read_chunk_file(zlib.clone()).unwrap(), zlib);
    let nox = wrap(b"NOX\0", 9, &[0; 4]);
    assert_eq!(
        read_chunk_file(nox).unwrap_err().kind(),
        ErrorKind::Unsupported
    );
}

fn zlib_fixtures() -> impl Iterator<Item = (&'static str, Vec<u8>, usize, u64)> {
    include_str!("fixtures/zlib.txt").lines().map(|row| {
        let fields: Vec<_> = row.split_whitespace().collect();
        assert_eq!(fields.len(), 4, "{row}");
        (
            fields[0],
            hex(fields[1]),
            fields[2].parse().unwrap(),
            u64::from_str_radix(fields[3], 16).unwrap(),
        )
    })
}

/// Streams made by zlib 1.3 (`zlib.compress`, levels 0-9; the generator is
/// target/tmp/cl40/mkzlib.py): stored, fixed and dynamic blocks, long runs
/// and 70,000-byte inputs that reach back across the whole window.
#[test]
fn zlib_matches_streams_made_by_zlib() {
    for (name, stream, size, hash) in zlib_fixtures() {
        let out = zlib_decode(&stream, size).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(out.len(), size, "{name}");
        assert_eq!(fnv(&out), hash, "{name}");
        let wrapped = wrap(b"ZL5\0", size as i32, &stream);
        assert_eq!(declared_size(&wrapped), Some(size as i32));
        assert_eq!(decompress(&wrapped).unwrap(), out, "{name}");
        // `z_uncompress` into a buffer one byte short is an error.
        if size > 0 {
            assert!(zlib_decode(&stream, size - 1).is_err(), "{name}");
        }
    }
}

#[test]
fn malformed_zlib_is_an_error_never_a_panic() {
    for (name, stream, size, _) in zlib_fixtures() {
        for end in 0..stream.len().min(400) {
            assert!(
                zlib_decode(&stream[..end], size).is_err(),
                "{name} cut at {end}"
            );
        }
        // Flipping a bit anywhere either fails or decodes to other bytes the
        // Adler-32 rejects; it never panics or decodes silently wrong.
        for index in (0..stream.len()).step_by(7) {
            for bit in [0x01u8, 0x10, 0x80] {
                let mut bad = stream.clone();
                bad[index] ^= bit;
                if let Ok(out) = zlib_decode(&bad, size) {
                    assert_eq!(adler32(&out).to_be_bytes(), stream[stream.len() - 4..]);
                }
            }
        }
    }
    let (_, text, size, _) = zlib_fixtures().find(|f| f.0 == "text-l5").unwrap();
    let mut bad = text.clone();
    *bad.last_mut().unwrap() ^= 1;
    assert!(zlib_decode(&bad, size).is_err(), "Adler-32 mismatch");
    let mut dictionary = text.clone();
    dictionary[1] = 0x20 | (31 - (u16::from(dictionary[0]) << 8 | 0x20) % 31) as u8;
    assert!(zlib_decode(&dictionary, size).is_err(), "preset dictionary");
    let mut header = text;
    header[1] ^= 1;
    assert!(zlib_decode(&header, size).is_err(), "header check");
    assert_eq!(adler32(b"Wikipedia"), 0x11e6_0398);
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Decodes every RefPack and zlib entry in the installed archives; reads only.
#[test]
fn decodes_every_refpack_file_in_a_local_installation() -> io::Result<()> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let mut paths = find_archives(Path::new(&game))?;
    if let Some(base) = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL") {
        paths.extend(find_archives(Path::new(&base))?);
    }
    paths.sort();
    paths.dedup();
    let (mut decoded, mut zlib, mut other) = (0, 0, 0);
    for path in paths {
        let mut archive = Archive::open(std::fs::File::open(&path)?)?;
        for index in 0..archive.entries().len() {
            let mut data = Vec::new();
            archive.copy_stored(index, &mut data)?;
            let name = archive.entries()[index].escaped_name();
            match detect(&data) {
                None => {}
                Some(Compression::RefPack) => {
                    let declared = declared_size(&data).unwrap();
                    let (out, used) = refpack_decode(&data[8..])
                        .unwrap_or_else(|e| panic!("{}: {name}: {e}", path.display()));
                    assert_eq!(out.len() as i32, declared, "{name}");
                    assert_eq!(used, data.len() - 8, "{name} has trailing bytes");
                    assert!(out.starts_with(b"CkMp"), "{name} is not a chunk file");
                    assert_eq!(read_chunk_file(data)?, out);
                    decoded += 1;
                }
                Some(Compression::Zlib(_)) => {
                    let declared = declared_size(&data).unwrap();
                    let out = decompress(&data)
                        .unwrap_or_else(|e| panic!("{}: {name}: {e}", path.display()));
                    assert_eq!(out.len() as i32, declared, "{name}");
                    assert!(out.starts_with(b"CkMp"), "{name} is not a chunk file");
                    assert_eq!(read_chunk_file(data)?, out);
                    zlib += 1;
                }
                Some(kind) => {
                    eprintln!("not ported: {kind:?} {}: {name}", path.display());
                    other += 1;
                }
            }
        }
    }
    eprintln!("decoded {decoded} RefPack and {zlib} zlib files; {other} in unported formats");
    assert!(decoded > 0);
    Ok(())
}
