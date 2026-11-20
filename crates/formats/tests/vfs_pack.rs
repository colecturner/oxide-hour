use oxide_hour_formats::vfs::{
    find_pack_start, pack_tail, FileSystem, GameProfile, ModDir, Source, PACK_MAGIC,
};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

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

fn scratch(name: &str) -> PathBuf {
    let dir =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("pack-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn read(system: &mut FileSystem, name: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    system.copy(name, &mut out).unwrap().map(|_| out)
}

/// An installation with a stock archive pair, a base game, loose files,
/// a mod with a launcher file map and a shadowed record.
fn install(root: &Path) -> (PathBuf, PathBuf, ModDir) {
    let game = root.join("ZeroHour");
    let base = root.join("Generals");
    let shw = root.join("Mod");
    write(
        &game.join("INIZH.big"),
        &archive(&[
            (b"Data\\INI\\a.ini", b"zh a"),
            (b"Data\\INI\\b.ini", b"zh b"),
            (b"Data\\INI\\Object\\unit.ini", b"zh unit"),
        ]),
    );
    write(
        &game.join("WindowZH.big"),
        // Shadowed by INIZH.big's a.ini: never resolved, never stored.
        &archive(&[
            (b"Data\\INI\\a.ini", b"shadowed"),
            (b"Window\\m.wnd", b"menu"),
        ]),
    );
    write(
        &base.join("INI.big"),
        &archive(&[
            (b"Data\\INI\\c.ini", b"base c"),
            (b"Maps\\x\\x.map", b"map"),
        ]),
    );
    write(
        &game.join("Data/Scripts/SkirmishScripts.scb"),
        b"stock loose",
    );
    write(&game.join("Data/INI/Object/loose.ini"), b"loose unit");
    write(&game.join("Data/Movies.dir/skip.bik"), b"dotted dir");
    write(&game.join("generals.exe"), b"MZ program");
    write(
        &shw.join("!Mod_ini.gib"),
        &archive(&[
            (b"Data\\INI\\b.ini", b"mod b"),
            (b"Data\\Scripts\\SkirmishScripts.scb", b"mod scripts"),
        ]),
    );
    write(&shw.join("Data/Movies/intro.bik"), b"mod movie");
    let mut mod_dir = ModDir::new(&shw);
    mod_dir.add_file_map(
        b"!Mod_ini.gib > !Mod_ini.big\r\n\
          Data\\Scripts\\SkirmishScripts.scb > Data\\Scripts\\SkirmishScripts.bcs\r\n",
    );
    (game, base, mod_dir)
}

/// The mod of [`install`] again, as a second file system needs its own.
fn mod_dir_again(root: &Path) -> ModDir {
    let mut mod_dir = ModDir::new(root.join("Mod"));
    mod_dir.add_file_map(
        b"!Mod_ini.gib > !Mod_ini.big\r\n\
          Data\\Scripts\\SkirmishScripts.scb > Data\\Scripts\\SkirmishScripts.bcs\r\n",
    );
    mod_dir
}

const NAMES: &[&[u8]] = &[
    b"Data\\INI\\a.ini",
    b"data/ini/B.INI",
    b"Data\\INI\\c.ini",
    b"Data\\INI\\Object\\unit.ini",
    b"Data\\INI\\Object\\loose.ini",
    b"Data\\Scripts\\SkirmishScripts.scb",
    b"Data\\Scripts\\SkirmishScripts.bcs",
    b"Data\\Movies\\intro.bik",
    b"Data\\Movies.dir\\skip.bik",
    b"Window\\m.wnd",
    b"Maps\\x\\x.map",
    b"generals.exe",
    b"INIZH.big",
    b"missing.ini",
    b"Data\\..\\Data\\INI\\a.ini",
];

const LISTINGS: &[(&[u8], &[u8])] = &[
    (b"Data\\INI\\", b"*.ini"),
    (b"Data\\INI\\Object\\", b"*.ini"),
    (b"Data\\Scripts\\", b"*"),
    (b"Data\\", b"*.bik"),
    (b"Maps\\", b"*.map"),
];

/// A pack of a modded installation reads every name, and lists every
/// directory, exactly as the installation does, except the programs and
/// archives it leaves out as loose files.
#[test]
fn a_pack_reads_and_lists_as_the_installation_does() {
    let root = scratch("same");
    let (game, base, mod_dir) = install(&root);
    let mut original = FileSystem::open_with_mods(&game, &[mod_dir], Some(&base)).unwrap();
    let pack_path = root.join("profile.idpk");
    let mut out = Cursor::new(Vec::new());
    let stats = original.write_pack(&mut out, &[]).unwrap();
    assert_eq!(stats.archives, 4);
    assert_eq!(stats.records, 9);
    assert_eq!(
        stats.stored, 7,
        "WindowZH's a.ini and INIZH's b.ini (under the mod's) are not stored"
    );
    let bytes = out.into_inner();
    // No host path goes into a pack: the archives are named below their
    // roots, and nothing names the directories they were read from.
    let host = root.to_string_lossy().into_owned();
    assert!(!bytes.windows(host.len()).any(|w| w == host.as_bytes()));
    for tagged in [
        &b"mod0:!Mod_ini.gib"[..],
        b"game:INIZH.big",
        b"game:WindowZH.big",
        b"base:INI.big",
    ] {
        assert!(
            bytes.windows(tagged.len()).any(|w| w == tagged),
            "{}",
            String::from_utf8_lossy(tagged)
        );
    }
    fs::write(&pack_path, bytes).unwrap();
    // A pack beside the installation is never taken in as one of its files.
    fs::copy(&pack_path, game.join("Data").join("old.idpk")).unwrap();
    let mut beside = Cursor::new(Vec::new());
    FileSystem::open_with_mods(&game, &[mod_dir_again(&root)], Some(&base))
        .unwrap()
        .write_pack(&mut beside, &[])
        .unwrap();
    assert_eq!(beside.into_inner(), fs::read(&pack_path).unwrap());

    let mut pack = FileSystem::open_pack(&pack_path).unwrap();
    assert!(pack.is_pack());
    assert_eq!(pack.archives().count(), 4);
    for &name in NAMES {
        let expected = match name {
            b"generals.exe" | b"INIZH.big" => None,
            _ => read(&mut original, name),
        };
        assert_eq!(
            read(&mut pack, name),
            expected,
            "{}",
            String::from_utf8_lossy(name)
        );
    }
    assert!(matches!(
        pack.resolve(b"Data\\Movies\\intro.bik").unwrap(),
        Some(Source::PackedLoose(_))
    ));
    for &(directory, pattern) in LISTINGS {
        assert_eq!(
            pack.list_files(directory, pattern).unwrap(),
            original.list_files(directory, pattern).unwrap(),
            "{}{}",
            String::from_utf8_lossy(directory),
            String::from_utf8_lossy(pattern)
        );
    }
    // A shadowed record keeps its directory entry but has no payload:
    // WindowZH.big mounts third, after !Mod_ini.big and INIZH.big.
    assert!(pack
        .archives()
        .nth(2)
        .unwrap()
        .to_string_lossy()
        .ends_with("!game:WindowZH.big"));
    let mut sink = Vec::new();
    assert!(pack.copy_archive_entry(2, 0, &mut sink).is_err());
    assert_eq!(pack.copy_archive_entry(2, 1, &mut sink).unwrap(), 4);

    // Repacking a pack gives the same pack.
    let mut again = Cursor::new(Vec::new());
    pack.write_pack(&mut again, &[]).unwrap();
    assert_eq!(again.into_inner(), fs::read(&pack_path).unwrap());
}

/// The single-executable layout: a program with the pack appended and a
/// tail naming its start mounts like the pack itself, through the pack
/// profile.
#[test]
fn a_pack_appended_to_a_program_mounts_through_its_tail() {
    let root = scratch("embedded");
    let (game, base, _) = install(&root);
    let mut original = FileSystem::open(&game, Some(&base)).unwrap();
    let mut out = Cursor::new(Vec::new());
    original.write_pack(&mut out, &[]).unwrap();
    let pack = out.into_inner();
    assert_eq!(&pack[..4], PACK_MAGIC);

    let program = b"\x7fELF a program of some length".repeat(37);
    let mut joined = program.clone();
    joined.extend_from_slice(&pack);
    joined.extend_from_slice(&pack_tail(program.len() as u64));
    let exe = root.join("iron-dunes");
    fs::write(&exe, &joined).unwrap();
    assert_eq!(
        find_pack_start(&mut fs::File::open(&exe).unwrap()).unwrap(),
        Some(program.len() as u64)
    );
    let mut embedded = GameProfile::Pack(exe.clone())
        .open(Path::new(""), None)
        .unwrap();
    for &name in NAMES {
        if name == b"generals.exe" || name == b"INIZH.big" {
            continue;
        }
        assert_eq!(read(&mut embedded, name), read(&mut original, name));
    }
    assert!(
        find_pack_start(&mut fs::File::open(game.join("INIZH.big")).unwrap())
            .unwrap()
            .is_none()
    );
    assert!(FileSystem::open_pack(&game.join("INIZH.big")).is_err());
}

/// A pack written with the stock view mounts as the mod's profile by
/// default and as the plain installation through the stock view, each
/// reading every name as its source did; the shared payloads are stored once.
#[test]
fn a_pack_holds_the_mod_and_the_stock_game() {
    let root = scratch("stockview");
    let (game, base, mod_dir) = install(&root);
    let mut modded = FileSystem::open_with_mods(&game, &[mod_dir], Some(&base)).unwrap();
    let mut stock = FileSystem::open_with_mods(&game, &[], Some(&base)).unwrap();
    let mut out = Cursor::new(Vec::new());
    modded
        .write_pack_with_stock(Some(&mut stock), &mut out, &[])
        .unwrap();
    let mut single = Cursor::new(Vec::new());
    modded.write_pack(&mut single, &[]).unwrap();
    let pack_path = root.join("both.idpk");
    let bytes = out.into_inner();
    assert!(
        bytes.len() < single.into_inner().len() + 1000,
        "the stock view reuses the shared payloads"
    );
    fs::write(&pack_path, bytes).unwrap();
    assert!(oxide_hour_formats::vfs::pack_has_stock_view(&pack_path).unwrap());
    let mut main = FileSystem::open_pack(&pack_path).unwrap();
    let mut view = FileSystem::open_pack_view(&pack_path, true).unwrap();
    let mut modded =
        FileSystem::open_with_mods(&game, &[mod_dir_again(&root)], Some(&base)).unwrap();
    let mut stock = FileSystem::open_with_mods(&game, &[], Some(&base)).unwrap();
    // Programs and archives are not packed as loose files.
    for name in NAMES
        .iter()
        .filter(|n| **n != b"generals.exe" && **n != b"INIZH.big")
    {
        assert_eq!(
            read(&mut main, name),
            read(&mut modded, name),
            "mod {}",
            String::from_utf8_lossy(name)
        );
        assert_eq!(
            read(&mut view, name),
            read(&mut stock, name),
            "stock {}",
            String::from_utf8_lossy(name)
        );
    }
    // The mod's files are not in the stock view.
    assert_eq!(read(&mut view, b"Data\\Movies\\intro.bik"), None);
    assert_eq!(read(&mut view, b"Data\\INI\\b.ini"), Some(b"zh b".to_vec()));
    assert_eq!(
        read(&mut main, b"Data\\INI\\b.ini"),
        Some(b"mod b".to_vec())
    );
    for (directory, pattern) in LISTINGS {
        assert_eq!(
            view.list_files(directory, pattern).unwrap(),
            stock.list_files(directory, pattern).unwrap()
        );
    }
    assert!(matches!(
        GameProfile::from_name(&format!("packstock:{}", pack_path.display()), None),
        Ok(GameProfile::PackStock(_))
    ));
    // A pack without the stock view has none to open.
    let mut plain = Cursor::new(Vec::new());
    main.write_pack(&mut plain, &[]).unwrap();
    let plain_path = root.join("plain.idpk");
    fs::write(&plain_path, plain.into_inner()).unwrap();
    assert!(!oxide_hour_formats::vfs::pack_has_stock_view(&plain_path).unwrap());
    assert!(FileSystem::open_pack_view(&plain_path, true).is_err());
    let _ = fs::remove_dir_all(&root);
}

/// With `OXIDE_HOUR_PACKAGED_PROGRAMS` naming built packages (paths split
/// by the platform's separator), a copy of each cut 64 KiB into its pack
/// is found cut short, with its pack where the whole one's tail says.
#[test]
fn a_cut_short_copy_of_a_packaged_program_is_found() {
    use std::io::Read;
    let Some(list) = oxide_hour_core::env::var_os("OXIDE_HOUR_PACKAGED_PROGRAMS") else {
        eprintln!("skipped: set OXIDE_HOUR_PACKAGED_PROGRAMS");
        return;
    };
    let root = scratch("packaged");
    for exe in std::env::split_paths(&list) {
        let mut file = fs::File::open(&exe).unwrap();
        let whole = file.metadata().unwrap().len();
        let start = find_pack_start(&mut file).unwrap().expect("a pack");
        assert_eq!(
            oxide_hour_formats::vfs::find_truncated_pack(&mut file).unwrap(),
            None
        );
        let mut head = Vec::new();
        fs::File::open(&exe)
            .unwrap()
            .take(start + 65536)
            .read_to_end(&mut head)
            .unwrap();
        let cut = root.join("cut");
        fs::write(&cut, &head).unwrap();
        let found =
            oxide_hour_formats::vfs::find_truncated_pack(&mut fs::File::open(&cut).unwrap())
                .unwrap()
                .unwrap_or_else(|| panic!("{} cut short not found", exe.display()));
        assert_eq!(found.start, start, "{}", exe.display());
        let at_least = found.at_least.unwrap();
        assert!(
            at_least <= whole && at_least > whole / 2,
            "{at_least} {whole}"
        );
    }
    let _ = fs::remove_dir_all(&root);
}

/// A minimal 64-bit little-endian ELF program `len` bytes long: its one
/// program header covers the whole file.
fn elf_program(len: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; len];
    bytes[..4].copy_from_slice(b"\x7fELF");
    bytes[4] = 2; // 64-bit
    bytes[5] = 1; // little-endian
    bytes[32..40].copy_from_slice(&64u64.to_le_bytes()); // e_phoff
    bytes[54..56].copy_from_slice(&56u16.to_le_bytes()); // e_phentsize
    bytes[56..58].copy_from_slice(&1u16.to_le_bytes()); // e_phnum
    bytes[58..60].copy_from_slice(&64u16.to_le_bytes()); // e_shentsize
    let ph = 64;
    bytes[ph..ph + 4].copy_from_slice(&1u32.to_le_bytes()); // PT_LOAD
    bytes[ph + 32..ph + 40].copy_from_slice(&(len as u64).to_le_bytes()); // p_filesz
    bytes
}

/// A minimal PE program: one section whose raw data ends the file at `len`.
fn pe_program(len: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; len];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[60..64].copy_from_slice(&64u32.to_le_bytes());
    bytes[64..68].copy_from_slice(b"PE\0\0");
    bytes[70..72].copy_from_slice(&1u16.to_le_bytes()); // sections
    let section = 64 + 24;
    bytes[section + 16..section + 20].copy_from_slice(&((len - 512) as u32).to_le_bytes());
    bytes[section + 20..section + 24].copy_from_slice(&512u32.to_le_bytes());
    bytes
}

/// A program with a pack appended but its end cut off (an interrupted
/// copy) is told apart from a whole one and from a program with nothing
/// appended, with the least length a whole copy has.
#[test]
fn a_program_whose_pack_was_cut_short_is_found_with_its_whole_length() {
    use oxide_hour_formats::vfs::{executable_image_end, find_truncated_pack, TruncatedPack};
    let root = scratch("truncated");
    let (game, base, _) = install(&root);
    let mut out = Cursor::new(Vec::new());
    FileSystem::open(&game, Some(&base))
        .unwrap()
        .write_pack(&mut out, &[])
        .unwrap();
    let pack = out.into_inner();
    for (kind, program) in [("elf", elf_program(1000)), ("pe", pe_program(1536))] {
        let exe = root.join(format!("program-{kind}"));
        let open = || fs::File::open(&exe).unwrap();
        // Nothing appended (a --no-pack build): its image is the file.
        fs::write(&exe, &program).unwrap();
        assert_eq!(
            executable_image_end(&mut open()).unwrap(),
            Some(program.len() as u64),
            "{kind}"
        );
        assert_eq!(find_truncated_pack(&mut open()).unwrap(), None, "{kind}");
        // Whole: the tail finds the pack, nothing is cut short.
        let mut whole = program.clone();
        whole.extend_from_slice(&pack);
        whole.extend_from_slice(&pack_tail(program.len() as u64));
        fs::write(&exe, &whole).unwrap();
        assert_eq!(
            find_pack_start(&mut open()).unwrap(),
            Some(program.len() as u64)
        );
        assert_eq!(find_truncated_pack(&mut open()).unwrap(), None, "{kind}");
        // Cut short anywhere past the pack's header: found, with a whole
        // length no larger than the real one.
        let middle = (program.len() + whole.len()) / 2;
        for cut in [program.len() + 40, middle, whole.len() - 1] {
            fs::write(&exe, &whole[..cut]).unwrap();
            let found = find_truncated_pack(&mut open()).unwrap().expect(kind);
            assert_eq!(found.start, program.len() as u64, "{kind}");
            assert_eq!(found.len, cut as u64, "{kind}");
            let at_least = found.at_least.expect(kind);
            assert!(at_least <= whole.len() as u64, "{kind} {at_least}");
            assert!(at_least > program.len() as u64 + 32, "{kind}");
        }
        // Cut inside the header: still found, the whole length unknown.
        fs::write(&exe, &whole[..program.len() + 10]).unwrap();
        assert_eq!(
            find_truncated_pack(&mut open()).unwrap(),
            Some(TruncatedPack {
                start: program.len() as u64,
                len: program.len() as u64 + 10,
                at_least: None,
            }),
            "{kind}"
        );
        // Zero padding to the image's file alignment before the pack.
        let mut padded = program.clone();
        padded.extend_from_slice(&[0; 300]);
        padded.extend_from_slice(&pack[..100]);
        fs::write(&exe, &padded).unwrap();
        assert_eq!(
            find_truncated_pack(&mut open())
                .unwrap()
                .map(|found| found.start),
            Some(program.len() as u64 + 300),
            "{kind}"
        );
        // Other bytes after the image are not a pack.
        let mut other = program.clone();
        other.extend_from_slice(b"some signature or debug data");
        fs::write(&exe, &other).unwrap();
        assert_eq!(find_truncated_pack(&mut open()).unwrap(), None, "{kind}");
    }
    let _ = fs::remove_dir_all(&root);
}
