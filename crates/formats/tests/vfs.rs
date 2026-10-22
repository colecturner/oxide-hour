use iron_dunes_formats::big::Entry;
use iron_dunes_formats::vfs::{
    find_archives, find_loose, ArchiveIndex, ArchiveTree, FileSystem, Source,
};
use std::fs;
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

fn index(names: &[&[u8]]) -> ArchiveIndex {
    let entries: Vec<Entry> = names
        .iter()
        .map(|name| Entry {
            name: name.to_vec(),
            offset: 0,
            size: 0,
        })
        .collect();
    ArchiveIndex::new(&entries)
}

/// A fresh directory under Cargo's per-target scratch space.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("vfs-{name}"));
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

#[test]
fn archive_lookup_ignores_case_and_separator_style() {
    let index = index(&[
        b"Data\\INI\\GameData.ini",
        b"Art/Textures//A.TGA",
        b"Root.txt",
    ]);
    assert_eq!(index.lookup(b"data/ini/gamedata.ini"), Some(0));
    assert_eq!(index.lookup(b"DATA\\INI\\GAMEDATA.INI"), Some(0));
    assert_eq!(index.lookup(b"\\art\\textures\\a.tga"), Some(1));
    assert_eq!(index.lookup(b"root.TXT"), Some(2));
    assert_eq!(index.lookup(b"data/ini/missing.ini"), None);
    assert_eq!(index.lookup(b""), None);
}

#[test]
fn duplicate_names_in_one_archive_keep_the_last_record() {
    let index = index(&[b"a\\x.ini", b"A/X.INI", b"a\\y.ini"]);
    assert_eq!(index.lookup(b"a\\x.ini"), Some(1));
}

#[test]
fn original_dot_rule_decides_what_is_reachable() {
    let index = index(&[
        b"Art\\Old.Textures\\a.tga",
        b"Data\\v1.0\\readme",
        b"Data\\readme",
        b"Data\\noext\\file.ini",
    ]);
    // A dotted directory is still a directory while a '.' remains later on.
    assert_eq!(index.lookup(b"art\\old.textures\\a.tga"), Some(0));
    // With no '.' after it, a dotted directory is taken as the filename.
    assert_eq!(index.lookup(b"data\\v1.0\\readme"), None);
    // Names without any '.' are walked as directories and never found.
    assert_eq!(index.lookup(b"data\\readme"), None);
    assert_eq!(index.lookup(b"data\\noext\\file.ini"), Some(3));

    // The merged tree applies the same rule while loading, so it records
    // "v1.0" as a file of "data" that its archive cannot then open.
    let mut tree = ArchiveTree::default();
    tree.add(7, &index, false);
    assert_eq!(tree.lookup(b"data\\v1.0"), Some(7));
    assert_eq!(index.lookup(b"data\\v1.0"), None);
    assert_eq!(tree.lookup(b"data\\readme"), None);
    assert_eq!(tree.lookup(b"art/old.textures/A.TGA"), Some(7));
}

#[test]
fn earlier_archives_win_unless_loaded_with_overwrite() {
    let first = index(&[b"data\\ini\\a.ini", b"data\\ini\\b.ini"]);
    let second = index(&[b"Data\\INI\\A.ini", b"data\\ini\\c.ini"]);
    let modded = index(&[b"data\\ini\\b.ini"]);
    let mut tree = ArchiveTree::default();
    tree.add(0, &first, false);
    tree.add(1, &second, false);
    assert_eq!(tree.lookup(b"data\\ini\\a.ini"), Some(0));
    assert_eq!(tree.lookup(b"data\\ini\\c.ini"), Some(1));
    tree.add(2, &modded, true);
    assert_eq!(tree.lookup(b"data\\ini\\b.ini"), Some(2));
    assert_eq!(tree.lookup(b"data\\ini\\a.ini"), Some(0));
}

#[test]
fn entries_ending_in_a_separator_are_not_listed() {
    // Retail PatchZH.big begins with an empty "Data\*" record.
    let index = index(&[b"Data\\", b"Data\\*", b"Data\\x.ini"]);
    let mut tree = ArchiveTree::default();
    tree.add(0, &index, false);
    assert_eq!(tree.lookup(b"data\\x.ini"), Some(0));
    assert_eq!(tree.lookup(b"data\\"), None);
    assert_eq!(tree.lookup(b"data\\*"), None);
}

#[test]
fn archives_load_in_case_insensitive_name_order() {
    let dir = scratch("order");
    for name in [
        "b.BIG",
        "A.big",
        "_x.big",
        "Sub/c.big",
        "Sub/Deeper/d.big",
        "dotted.dir/e.big",
        "f.bigx",
        "g.txt",
    ] {
        write(&dir.join(name), b"");
    }
    let found: Vec<_> = find_archives(&dir)
        .unwrap()
        .into_iter()
        .map(|path| path.strip_prefix(&dir).unwrap().to_path_buf())
        .collect();
    // _stricmp compares lowercase bytes, so '_' sorts before letters.
    let expected: Vec<PathBuf> = ["_x.big", "A.big", "b.BIG", "Sub/c.big", "Sub/Deeper/d.big"]
        .iter()
        .map(PathBuf::from)
        .collect();
    assert_eq!(found, expected);
}

#[test]
fn loose_lookup_is_case_insensitive_and_stays_inside_root() {
    let dir = scratch("loose");
    write(&dir.join("Data/INI/GameData.ini"), b"loose");
    let found = find_loose(&dir, b"data\\ini\\GAMEDATA.INI").unwrap();
    assert_eq!(found, Some(dir.join("Data/INI/GameData.ini")));
    assert_eq!(
        find_loose(&dir, b"Data/./INI//GameData.ini").unwrap(),
        found
    );
    for refused in [
        b"../loose/Data/INI/GameData.ini".as_slice(),
        b"Data\\..\\Data\\INI\\GameData.ini",
        b"\\Data\\INI\\GameData.ini",
        b"C:Data\\INI\\GameData.ini",
        b"Data\\INI",
        b"",
    ] {
        assert_eq!(find_loose(&dir, refused).unwrap(), None);
    }
}

#[test]
fn file_system_follows_the_original_read_order() {
    let root = scratch("system");
    let game = root.join("ZeroHour");
    let base = root.join("Generals");
    write(
        &game.join("INIZH.big"),
        &archive(&[(b"Data\\INI\\a.ini", b"zh"), (b"Data\\INI\\b.ini", b"zh")]),
    );
    write(
        &base.join("INI.big"),
        &archive(&[
            (b"Data\\INI\\a.ini", b"base"),
            (b"Data\\INI\\c.ini", b"base"),
        ]),
    );
    write(&game.join("Broken.big"), b"not an archive");
    write(&game.join("data/ini/b.ini"), b"loose");

    let mut system = FileSystem::open(&game, Some(&base)).unwrap();
    let archives: Vec<_> = system.archives().map(Path::to_path_buf).collect();
    assert_eq!(archives, [game.join("INIZH.big"), base.join("INI.big")]);
    assert_eq!(system.skipped().len(), 1);
    assert_eq!(system.skipped()[0].0, game.join("Broken.big"));

    assert_eq!(
        read(&mut system, b"Data\\INI\\a.ini").as_deref(),
        Some(b"zh".as_slice())
    );
    assert_eq!(
        read(&mut system, b"DATA/INI/B.INI").as_deref(),
        Some(b"loose".as_slice())
    );
    assert_eq!(
        read(&mut system, b"data\\ini\\c.ini").as_deref(),
        Some(b"base".as_slice())
    );
    assert_eq!(read(&mut system, b"data\\ini\\d.ini"), None);
    assert_eq!(
        system.resolve(b"data\\ini\\c.ini").unwrap(),
        Some(Source::Archive {
            archive: 1,
            entry: 1
        })
    );

    let mod_big = root.join("Mod.big");
    write(&mod_big, &archive(&[(b"data\\ini\\a.ini", b"mod")]));
    system.load_mod_archive(&mod_big).unwrap();
    assert_eq!(
        read(&mut system, b"Data\\INI\\a.ini").as_deref(),
        Some(b"mod".as_slice())
    );
    assert!(system.load_mod_archive(&root.join("missing.big")).is_err());
}

/// Opt-in: IRON_DUNES_INSTALL=<Zero Hour dir> [IRON_DUNES_BASE_INSTALL=<Generals dir>].
/// Reads the installation only; nothing is written to it.
#[test]
fn resolves_files_in_a_local_installation() {
    let Some(game) = std::env::var_os("IRON_DUNES_INSTALL") else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = std::env::var_os("IRON_DUNES_BASE_INSTALL");
    let system = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    for (path, error) in system.skipped() {
        eprintln!("skipped {}: {error}", path.display());
    }
    assert!(system.skipped().is_empty());
    assert!(system.archives().next().is_some());
    assert!(system
        .resolve(b"Data\\INI\\GameData.ini")
        .unwrap()
        .is_some());
}

#[test]
fn duplicate_ini_archive_in_data_ini_is_never_mounted() {
    let root = scratch("duplicate");
    let game = root.join("ZeroHour");
    write(
        &game.join("INIZH.big"),
        &archive(&[(b"Data\\INI\\a.ini", b"root")]),
    );
    write(
        &game.join("data/Ini/iniZH.BIG"),
        &archive(&[(b"Data\\INI\\a.ini", b"stale")]),
    );
    write(
        &game.join("Data/INI/Other.big"),
        &archive(&[(b"Data\\INI\\b.ini", b"kept")]),
    );
    let mut system = FileSystem::open(&game, None).unwrap();
    assert_eq!(system.archives().count(), 2);
    assert_eq!(
        read(&mut system, b"Data\\INI\\a.ini").as_deref(),
        Some(b"root".as_slice())
    );
    assert_eq!(
        read(&mut system, b"Data\\INI\\b.ini").as_deref(),
        Some(b"kept".as_slice())
    );
}
