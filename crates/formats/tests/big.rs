use iron_dunes_formats::big::Archive;
use std::io::{self, Cursor};

fn archive(files: &[(&[u8], &[u8])]) -> Vec<u8> {
    let index_end = 16 + files.iter().map(|(name, _)| 9 + name.len()).sum::<usize>();
    let size = index_end + files.iter().map(|(_, data)| data.len()).sum::<usize>();
    let mut bytes = b"BIGF".to_vec();
    bytes.extend_from_slice(&(size as u32).to_le_bytes());
    bytes.extend_from_slice(&(files.len() as u32).to_be_bytes());
    bytes.extend_from_slice(&(index_end as u32).to_be_bytes());
    let mut offset = index_end;
    for (name, data) in files {
        bytes.extend_from_slice(&(offset as u32).to_be_bytes());
        bytes.extend_from_slice(&(data.len() as u32).to_be_bytes());
        bytes.extend_from_slice(name);
        bytes.push(0);
        offset += data.len();
    }
    for (_, data) in files {
        bytes.extend_from_slice(data);
    }
    bytes
}

#[test]
fn reads_directory_and_exact_stored_bytes() {
    let data = vec![0xab; 300];
    let mut big = Archive::open(Cursor::new(archive(&[
        (b"Data\\INI\\Test.ini", &data),
        (b"empty", b""),
        (b"binary", b"\0\xff\x10"),
    ])))
    .unwrap();
    assert_eq!(big.entries().len(), 3);
    assert_eq!(big.entries()[0].name, b"Data\\INI\\Test.ini");
    assert_eq!(big.entries()[0].size, 300);
    for (index, expected) in [
        (2, b"\0\xff\x10".as_slice()),
        (0, data.as_slice()),
        (1, b""),
    ] {
        let mut actual = Vec::new();
        assert_eq!(
            big.copy_stored(index, &mut actual).unwrap(),
            expected.len() as u64
        );
        assert_eq!(actual, expected);
    }
    assert_eq!(
        big.copy_stored(3, &mut Vec::new()).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
}

#[test]
fn preserves_duplicate_and_non_utf8_names_without_interpreting_paths() {
    let mut big = Archive::open(Cursor::new(archive(&[
        (b"../A", b"first"),
        (b"../A", b"last"),
        (b"\xff\n\t", b""),
    ])))
    .unwrap();
    assert_eq!(big.entries()[0].name, big.entries()[1].name);
    assert_eq!(big.entries()[2].escaped_name(), "\\xff\\n\\t");
    let mut bytes = Vec::new();
    big.copy_stored(1, &mut bytes).unwrap();
    assert_eq!(bytes, b"last");
}

#[test]
fn ignores_nonfunctional_header_words_like_upstream() {
    let mut bytes = archive(&[(b"a", b"data")]);
    bytes[4..8].copy_from_slice(&[0xff; 4]);
    bytes[12..16].copy_from_slice(&[0xff; 4]);
    let big = Archive::open(Cursor::new(bytes)).unwrap();
    assert_eq!(&big.header()[12..16], &[0xff; 4]);
    assert_eq!(big.entries()[0].size, 4);
}

#[test]
fn accepts_empty_archive_and_payload_padding() {
    assert!(Archive::open(Cursor::new(archive(&[])))
        .unwrap()
        .entries()
        .is_empty());
    let mut bytes = archive(&[(b"a", b"abc")]);
    let offset = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    bytes.splice(offset as usize..offset as usize, [0; 8]);
    bytes[16..20].copy_from_slice(&(offset + 8).to_be_bytes());
    let mut big = Archive::open(Cursor::new(bytes)).unwrap();
    let mut payload = Vec::new();
    big.copy_stored(0, &mut payload).unwrap();
    assert_eq!(payload, b"abc");
}

#[test]
fn zero_size_entry_does_not_bound_directory() {
    // Mirrors retail PatchZH.big, whose first record is "Data\*" at offset 0.
    let mut bytes = archive(&[(b"Data\\*", b""), (b"a", b"abc")]);
    bytes[16..20].copy_from_slice(&0u32.to_be_bytes());
    let mut big = Archive::open(Cursor::new(bytes)).unwrap();
    assert_eq!(big.entries()[0].offset, 0);
    let mut payload = Vec::new();
    big.copy_stored(1, &mut payload).unwrap();
    assert_eq!(payload, b"abc");
}

#[test]
fn rejects_every_truncation_of_valid_nonempty_archive() {
    let bytes = archive(&[(b"Data/test.ini", b"abcd")]);
    for end in 0..bytes.len() {
        assert!(
            Archive::open(Cursor::new(&bytes[..end])).is_err(),
            "accepted truncation at {end}"
        );
    }
}

#[test]
fn rejects_malformed_indexes_and_ranges() {
    let valid = archive(&[(b"abc", b"data")]);
    for (start, patch) in [
        (0, *b"BIG4"),
        (8, u32::MAX.to_be_bytes()),
        (16, 0u32.to_be_bytes()),
        (16, u32::MAX.to_be_bytes()),
        (20, u32::MAX.to_be_bytes()),
    ] {
        let mut bytes = valid.clone();
        bytes[start..start + 4].copy_from_slice(&patch);
        assert!(Archive::open(Cursor::new(bytes)).is_err());
    }
    let mut unterminated = valid.clone();
    unterminated[27] = b'x';
    assert!(Archive::open(Cursor::new(unterminated)).is_err());
    assert!(Archive::open(Cursor::new(archive(&[(b"", b"data")]))).is_err());
    assert!(Archive::open(Cursor::new(archive(&[(&vec![b'x'; 4097], b"")]))).is_err());
}

#[test]
fn rejects_later_record_overlapping_earlier_payload() {
    let mut bytes = archive(&[(b"a", b"first"), (b"b", b"second")]);
    bytes[16..20].copy_from_slice(&27u32.to_be_bytes());
    assert!(Archive::open(Cursor::new(bytes)).is_err());
}

#[test]
fn propagates_output_failure() {
    struct Fails;
    impl io::Write for Fails {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut big = Archive::open(Cursor::new(archive(&[(b"a", b"data")]))).unwrap();
    assert_eq!(
        big.copy_stored(0, &mut Fails).unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );
}
