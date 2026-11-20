use oxide_hour_formats::big::Entry;
use oxide_hour_formats::vfs::{
    find_archives, find_loose, ArchiveIndex, ArchiveTree, FileSystem, GameProfile, ModDir, Source,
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

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Reads the installation only; nothing is written to it.
#[test]
fn resolves_files_in_a_local_installation() {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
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

/// A data mod installed into the game directory joins its single `_stricmp`
/// ordered archive search: `!`-prefixed archives sort first and so keep
/// their files (`Win32BIGFileSystem::loadBigFilesFromDirectory` without
/// overwrite), names sorting after a stock archive lose to it, and the base
/// game's archives still come last.
#[test]
fn mod_archives_merge_into_the_game_directory_order() {
    let root = scratch("mod-order");
    let game = root.join("ZeroHour");
    let base = root.join("Generals");
    let shw = root.join("Mod");
    write(
        &game.join("INIZH.big"),
        &archive(&[(b"Data\\INI\\a.ini", b"zh"), (b"Data\\INI\\b.ini", b"zh")]),
    );
    write(
        &base.join("INI.big"),
        &archive(&[
            (b"Data\\INI\\c.ini", b"base"),
            (b"Data\\INI\\d.ini", b"base"),
        ]),
    );
    write(
        &shw.join("!Mod_ini.gib"),
        &archive(&[(b"Data\\INI\\a.ini", b"mod"), (b"Data\\INI\\c.ini", b"mod")]),
    );
    write(
        &shw.join("Zz.big"),
        &archive(&[(b"Data\\INI\\b.ini", b"late")]),
    );
    write(
        &shw.join("!!Icons.gib"),
        &archive(&[(b"Data\\INI\\a.ini", b"icons")]),
    );
    write(&shw.join("notes.txt"), b"not an archive");

    let mods = [ModDir::new(&shw)];
    let mut system = FileSystem::open_with_mods(&game, &mods, Some(&base)).unwrap();
    let archives: Vec<_> = system.archives().map(Path::to_path_buf).collect();
    assert_eq!(
        archives,
        [
            shw.join("!!Icons.gib"),
            shw.join("!Mod_ini.gib"),
            game.join("INIZH.big"),
            shw.join("Zz.big"),
            base.join("INI.big"),
        ]
    );
    for (name, data) in [
        (b"Data\\INI\\a.ini", b"icons".as_slice()),
        (b"Data\\INI\\b.ini", b"zh"),
        (b"Data\\INI\\c.ini", b"mod"),
        (b"Data\\INI\\d.ini", b"base"),
    ] {
        assert_eq!(read(&mut system, name).as_deref(), Some(data));
    }

    // No mods: exactly the stock order.
    let stock = FileSystem::open_with_mods(&game, &[], Some(&base)).unwrap();
    let plain = FileSystem::open(&game, Some(&base)).unwrap();
    assert!(stock.archives().eq(plain.archives()));
}

/// A GenLauncher-style file map mounts only the archives it renames to
/// `.big` and hides the game directory's loose files it renames away, the
/// way ShockWave's launcher prepares the directory before starting the game.
#[test]
fn launcher_file_map_selects_archives_and_hides_loose_files() {
    let root = scratch("mod-map");
    let game = root.join("ZeroHour");
    let shw = root.join("Mod");
    write(
        &game.join("ScriptsZH.big"),
        &archive(&[(b"Data\\Scripts\\SkirmishScripts.scb", b"stock big")]),
    );
    write(
        &game.join("Data/Scripts/SkirmishScripts.scb"),
        b"stock loose",
    );
    write(&game.join("Data/Scripts/Other.scb"), b"other");
    write(
        &shw.join("!Mod_scripts.gib"),
        &archive(&[(b"Data\\Scripts\\SkirmishScripts.scb", b"mod")]),
    );
    write(
        &shw.join("!!Classic.gib"),
        &archive(&[(b"Data\\Scripts\\SkirmishScripts.scb", b"classic")]),
    );
    write(&shw.join("Data/Movies/Intro.bik"), b"mod movie");
    write(&game.join("Data/Movies/Intro.bik"), b"stock movie");

    let mut mod_dir = ModDir::new(&shw);
    mod_dir.add_file_map(
        b"!Mod_scripts.gib  > !Mod_scripts.big\r\n\
          Data\\Scripts\\SkirmishScripts.scb > Data\\Scripts\\SkirmishScripts.bcs\r\n\
          \r\n\
          !Mod_scripts.gib  < !Mod_scripts.big\r\n",
    );
    assert_eq!(mod_dir.renames.len(), 2);
    let mut system = FileSystem::open_with_mods(&game, &[mod_dir], None).unwrap();
    let archives: Vec<_> = system.archives().map(Path::to_path_buf).collect();
    assert_eq!(
        archives,
        [shw.join("!Mod_scripts.gib"), game.join("ScriptsZH.big")]
    );
    assert_eq!(
        read(&mut system, b"Data\\Scripts\\SkirmishScripts.scb").as_deref(),
        Some(b"mod".as_slice())
    );
    assert_eq!(
        read(&mut system, b"data/scripts/skirmishscripts.bcs").as_deref(),
        Some(b"stock loose".as_slice())
    );
    assert_eq!(
        read(&mut system, b"Data\\Movies\\Intro.bik").as_deref(),
        Some(b"mod movie".as_slice())
    );
    let listed = system.list_files(b"Data\\Scripts\\", b"*.scb").unwrap();
    assert_eq!(
        listed,
        [
            b"Data\\Scripts\\Other.scb".to_vec(),
            b"Data\\Scripts\\skirmishscripts.scb".to_vec()
        ]
    );
}

#[test]
fn game_profiles_resolve_their_mod_directories() {
    let root = scratch("mod-profile");
    let shw = root.join("ShockWave");
    write(
        &shw.join("Shockwave_Lnchr.dat"),
        b"!Shw_ini.gib > !Shw_ini.big\r\n",
    );
    write(
        &shw.join("Shw_ClassicCameos.dat"),
        b"!!Icons.gib > !!Icons.big\r\n",
    );
    assert_eq!(
        GameProfile::from_name("stock", None),
        Ok(GameProfile::Stock)
    );
    assert!(GameProfile::from_name("shockwave", None).is_err());
    let detected = GameProfile::detect(shw.clone());
    assert_eq!(detected.name(), "shockwave");
    assert_eq!(detected.mods().unwrap()[0].renames.len(), 1);
    let classic = GameProfile::from_name("ShockWave+Classic", Some(shw.clone())).unwrap();
    assert_eq!(classic.mods().unwrap()[0].renames.len(), 2);
    assert_eq!(GameProfile::detect(root.clone()), GameProfile::Mod(root));
}
