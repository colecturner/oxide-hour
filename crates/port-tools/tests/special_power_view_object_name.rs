// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `SpecialPowerModule::createViewObject` reads
//! `TheGlobalData->m_specialPowerViewObjectName`, which GameData.ini's
//! `SpecialPowerViewObject` sets (`reference/ea-SpecialPowerModule.cpp:
//! 486-520`). Loading the game data publishes it to the logic crate, so a
//! superweapon fired at a location makes its `SuperweaponPing`. Before, only
//! tests published the name, and no replay ever made the ping: in 15-07-24 at
//! frame 14876 an AI's A-10 strike made two jets where retail made the ping
//! first (object 3066) and drew its two `DeletionUpdate` lifetimes.
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::special_power::{
    set_special_power_view_object_name, special_power_view_object_name,
};
use oxide_hour_tools::headless::{load_game_data, InstallPaths};
use std::path::PathBuf;

/// Opt-in: `OXIDE_HOUR_INSTALL=<Zero Hour dir>` [and `OXIDE_HOUR_BASE_INSTALL`].
#[test]
fn loading_the_game_data_publishes_the_special_power_view_object() -> std::io::Result<()> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from);
    let paths = InstallPaths::new(PathBuf::from(game), base);
    let mut fs = FileSystem::open(&paths.game, paths.base.as_deref())?;
    set_special_power_view_object_name(b"");
    let data = load_game_data(&mut fs)?;
    assert_eq!(
        data.global_data.special_power_view_object_name,
        b"SuperweaponPing"
    );
    assert_eq!(special_power_view_object_name(), b"SuperweaponPing");
    Ok(())
}
