//! `lan_checksums` on the installation `IRON_DUNES_INSTALL` names (skipped
//! without one): the pair is the same on every call, and the content
//! checksum is the INI CRC continued, so it differs from the bare INI CRC.
//! Prints how long the lobby's checksum pass takes.

use std::time::Instant;

use iron_dunes_formats::ini::engine_ini_crc;
use iron_dunes_tools::headless::InstallPaths;
use iron_dunes_tools::lan_game::{content_crc, lan_checksums};

#[test]
fn checksums_of_the_install_are_stable() {
    let Ok(paths) = InstallPaths::from_env() else {
        eprintln!("IRON_DUNES_INSTALL is not set: skipped");
        return;
    };
    let start = Instant::now();
    let first = lan_checksums(&paths).expect("checksums");
    let elapsed = start.elapsed();
    let second = lan_checksums(&paths).expect("checksums");
    eprintln!(
        "lan_checksums: exe {:08x} ini {:08x} in {:?} (profile {})",
        first.0,
        first.1,
        elapsed,
        paths.profile.name()
    );
    assert_eq!(first, second);

    let mut fs = paths.open_file_system().expect("file system");
    let start = Instant::now();
    let ini = engine_ini_crc(&mut fs).expect("ini crc").total;
    let ini_time = start.elapsed();
    let start = Instant::now();
    let content = content_crc(&mut fs, ini).expect("content crc");
    eprintln!(
        "engine_ini_crc {ini:08x} in {ini_time:?}; content_crc {content:08x} in {:?}",
        start.elapsed()
    );
    assert_eq!(content, first.1);
    assert_ne!(content, ini);
}
