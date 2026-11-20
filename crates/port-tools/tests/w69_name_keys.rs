// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The startup name-key sequence owns keys 1-605 before the upgrade center:
//! the retail trace in `target/retail-traces/_Golden_-nk/` has
//! `DefaultUpgrade` 2265 and `Upgrade_InfantryCaptureBuilding` 2285, and a
//! replay records the latter in `MSG_QUEUE_UPGRADE`.
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_tools::headless::{load_game_data, InstallPaths};
use std::path::PathBuf;

/// Opt-in: `OXIDE_HOUR_INSTALL=<Zero Hour dir>` [and `OXIDE_HOUR_BASE_INSTALL`].
#[test]
fn startup_code_name_keys_match_retail_through_the_upgrades() -> std::io::Result<()> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from);
    let paths = InstallPaths::new(PathBuf::from(game), base);
    let mut fs = FileSystem::open(&paths.game, paths.base.as_deref())?;
    let mut data = load_game_data(&mut fs)?;

    // The file-existence cache and the first function-lexicon name.
    assert_eq!(
        data.name_keys.key_to_name(97),
        Some(&b"data\\english\\language9x.ini"[..])
    );
    assert_eq!(
        data.name_keys.key_to_name(100),
        Some(&b"IMECandidateMainDraw"[..])
    );
    // The module factory registration starts after the function lexicon.
    assert_eq!(
        data.name_keys.key_to_name(389),
        Some(&b"0AutoHealBehavior"[..])
    );
    // Player templates follow the code registrations.
    assert_eq!(
        data.name_keys.key_to_name(606),
        Some(&b"FactionCivilian"[..])
    );
    // `GameEngine::init`'s `verifyNameKeyID(2265)` and the first upgrade.
    assert_eq!(data.name_keys.name_to_key(b"DefaultUpgrade"), 2265);
    assert_eq!(
        data.name_keys
            .name_to_key(b"Upgrade_InfantryCaptureBuilding"),
        2285
    );
    Ok(())
}
