// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
use oxide_hour_tools::headless::{
    archive_index, find_stock_map, find_stock_map_in, run_scenario, stock_maps, stock_maps_in,
    ArchiveIndex, InstallPaths, ScenarioOptions,
};
use std::io;
use std::path::{Path, PathBuf};

/// A minimal BIG archive, as the formats tests build one.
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

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)
}

fn scratch(name: &str) -> io::Result<PathBuf> {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("oxide-hour-{name}-{}-{unique}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from);
    Some(InstallPaths::new(PathBuf::from(game), base))
}

#[test]
fn a_stock_skirmish_runs_two_frames() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let options = ScenarioOptions {
        map: Some("Tournament Desert".to_owned()),
        seed: 0,
        start_frame: 0,
        frames: 2,
    };
    let mut frames = Vec::new();
    let summary = run_scenario(&paths, &options, |_list, _ctx, frame| {
        frames.push(frame);
        Ok(())
    })?;
    assert!(
        summary
            .map_name
            .to_ascii_lowercase()
            .contains("tournament desert"),
        "map name {:?}",
        summary.map_name
    );
    assert!(summary.object_count > 0, "{} objects", summary.object_count);
    assert!(
        summary.player_count >= 3,
        "{} players",
        summary.player_count
    );
    assert_eq!(summary.frames_run, 2);
    assert!(
        summary.stop.is_none(),
        "stopped at {:?}",
        summary
            .stop
            .map(|(frame, error)| (frame, error.to_string()))
    );
    assert_eq!(frames, vec![0, 1]);
    Ok(())
}

#[test]
fn a_callback_error_is_returned_before_the_next_frame() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let options = ScenarioOptions {
        map: Some("Tournament Desert".to_owned()),
        seed: 0,
        start_frame: 0,
        frames: 5,
    };
    let mut calls = 0;
    let error = run_scenario(&paths, &options, |_list, _ctx, _frame| {
        calls += 1;
        if calls == 2 {
            Err(io::Error::other("callback stopped the scenario"))
        } else {
            Ok(())
        }
    })
    .expect_err("the second callback must fail the run");
    assert_eq!(error.kind(), io::ErrorKind::Other);
    assert_eq!(error.to_string(), "callback stopped the scenario");
    assert_eq!(calls, 2, "the callback ran again after returning an error");
    Ok(())
}

#[test]
fn zero_frames_run_no_callback() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let options = ScenarioOptions {
        map: Some("Tournament Desert".to_owned()),
        seed: 0,
        start_frame: 0,
        frames: 0,
    };
    let mut calls = 0;
    let summary = run_scenario(&paths, &options, |_list, _ctx, _frame| {
        calls += 1;
        Ok(())
    })?;
    assert_eq!(calls, 0);
    assert_eq!(summary.frames_run, 0);
    assert!(summary.object_count > 0, "the map was not placed");
    assert!(summary.stop.is_none(), "{:?}", summary.stop);
    Ok(())
}

#[test]
fn a_missing_map_is_not_found_and_defaults_are_stable() -> io::Result<()> {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let empty = std::env::temp_dir().join(format!(
        "oxide-hour-empty-install-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&empty)?;
    let paths = InstallPaths::new(&empty, None);
    let error =
        find_stock_map(&paths, Some("Missing")).expect_err("an empty archive list has no map");
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    assert!(
        error.to_string().contains("Missing"),
        "error did not name the map: {error}"
    );
    assert!(stock_maps(&paths)?.is_empty());
    std::fs::remove_dir_all(&empty)?;

    let empty_index: Vec<ArchiveIndex> = Vec::new();
    let error = find_stock_map_in(&empty_index, Some("Missing"), &paths.game)
        .expect_err("an empty index has no map");
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    assert!(error.to_string().contains("Missing"));

    assert_eq!(
        ScenarioOptions::default(),
        ScenarioOptions {
            map: None,
            seed: 0,
            start_frame: 0,
            frames: 1,
        }
    );
    Ok(())
}

#[test]
fn stock_maps_sort_deduplicate_and_keep_the_first_spelling() {
    let index = [
        ArchiveIndex::new(
            "first.big",
            vec![
                "Maps\\Zeta.map".to_owned(),
                "Maps\\Alpha.map".to_owned(),
                "Maps\\Dup.map".to_owned(),
                "readme.txt".to_owned(),
                "Maps\\Alpha.map".to_owned(),
            ],
        ),
        ArchiveIndex::new(
            "second.big",
            vec![
                "Maps\\Beta.map".to_owned(),
                "Maps\\DUP.MAP".to_owned(),
                "Maps\\alpha.MAP".to_owned(),
            ],
        ),
    ];
    assert_eq!(
        stock_maps_in(&index),
        vec![
            "Maps\\Alpha.map".to_owned(),
            "Maps\\Beta.map".to_owned(),
            "Maps\\Dup.map".to_owned(),
            "Maps\\Zeta.map".to_owned(),
        ]
    );
}

#[test]
fn archives_load_game_first_in_case_insensitive_name_order() -> io::Result<()> {
    let root = scratch("archive-order")?;
    let game = root.join("z-game");
    let base = root.join("a-base");
    std::fs::create_dir_all(&game)?;
    std::fs::create_dir_all(&base)?;
    // `_stricmp` puts `_x.big` before `A.big`, unlike a bytewise path sort;
    // the base directory's path sorts before the game's, but the engine loads
    // the game directory's archives first (`reference/ea-BIGFileSystem.cpp:
    // 61,73`; `reference/ea-ArchiveFileSystem.cpp:162-168`).
    write(&game.join("A.big"), &archive(&[]))?;
    write(&game.join("_x.big"), &archive(&[]))?;
    write(&base.join("base.big"), &archive(&[]))?;
    let paths = InstallPaths::new(&game, Some(base.clone()));
    let loaded: Vec<_> = archive_index(&paths)?
        .into_iter()
        .map(|archive| archive.path)
        .collect();
    assert_eq!(
        loaded,
        vec![
            game.join("_x.big"),
            game.join("A.big"),
            base.join("base.big")
        ]
    );
    std::fs::remove_dir_all(&root)?;
    Ok(())
}

#[test]
fn find_stock_map_prefers_the_game_archive() -> io::Result<()> {
    let root = scratch("archive-precedence")?;
    let game = root.join("z-game");
    let base = root.join("a-base");
    write(
        &game.join("MapsZH.big"),
        &archive(&[(b"Maps\\Tournament Desert.map", b"game-map")]),
    )?;
    write(
        &base.join("ZH_Generals").join("maps.big"),
        &archive(&[(b"Maps\\TOURNAMENT DESERT.MAP", b"base-map")]),
    )?;
    let paths = InstallPaths::new(&game, Some(base));
    let (name, bytes) = find_stock_map(&paths, Some("tournament desert"))?;
    assert_eq!(name, "Maps\\Tournament Desert.map");
    assert_eq!(bytes, b"game-map");
    assert_eq!(
        stock_maps(&paths)?,
        vec!["Maps\\Tournament Desert.map".to_owned()]
    );
    std::fs::remove_dir_all(&root)?;
    Ok(())
}
