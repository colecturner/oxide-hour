// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The LAN soak: two bot-driven human peers and two brutal computers (which
//! every peer's logic runs) for 30 000 frames over a lossy, jittery link
//! with outages, under the retail and the enhanced network profile. Too
//! long for CI, so ignored; run it with
//! `cargo test --release -p iron-dunes-tools --test lan_soak -- --ignored`
//! or `iron-dunes-tools lan-soak`. The report goes to stderr and to
//! `IRON_DUNES_SOAK_REPORT` (default `lan_soak_report.txt` in the test's
//! temporary directory).

use std::path::PathBuf;

use iron_dunes_net::profile::NetProfile;
use iron_dunes_tools::headless::InstallPaths;
use iron_dunes_tools::lan_game::{run_soak, soak_options};

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = std::env::var_os("IRON_DUNES_INSTALL") else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = std::env::var_os("IRON_DUNES_BASE_INSTALL").map(PathBuf::from);
    Some(InstallPaths::new(PathBuf::from(game), base))
}

#[test]
#[ignore = "a 30 000-frame soak per profile; minutes of wall time"]
fn soak_both_profiles() {
    let Some(paths) = opt_in_install() else {
        return;
    };
    let frames = std::env::var("IRON_DUNES_SOAK_FRAMES")
        .ok()
        .and_then(|f| f.parse().ok())
        .unwrap_or(30_000);
    let mut report = String::new();
    let mut ok = true;
    for profile in [NetProfile::Retail, NetProfile::Enhanced] {
        let result = run_soak(&paths, &soak_options(profile, 2, frames)).expect("the soak runs");
        eprint!("{}", result.text);
        report.push_str(&result.text);
        report.push_str(if result.ok { "ok\n\n" } else { "FAILED\n\n" });
        ok &= result.ok;
    }
    let path = std::env::var_os("IRON_DUNES_SOAK_REPORT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("lan_soak_report.txt"));
    std::fs::write(&path, &report).expect("write the report");
    eprintln!("report: {}", path.display());
    assert!(ok, "{report}");
}
