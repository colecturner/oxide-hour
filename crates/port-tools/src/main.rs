use iron_dunes_core::random::Random;
use iron_dunes_data::coverage::object_coverage;
use iron_dunes_formats::big::Archive;
use iron_dunes_formats::ini::engine_ini_crc;
use iron_dunes_formats::vfs::{FileSystem, Source};
use std::io::{self, Write};

const USAGE: &str = "\
Usage:
  iron-dunes-tools rng <u32 seed> <count up to 1000000>
  iron-dunes-tools big-list <archive.big>
  iron-dunes-tools big-read <archive.big> <entry index>
  iron-dunes-tools vfs-find <game dir> <name> [base game dir]
  iron-dunes-tools vfs-read <game dir> <name> [base game dir]
  iron-dunes-tools ini-crc <game dir> [base game dir]
  iron-dunes-tools object-coverage <game dir> [base game dir]

big-read and vfs-read write raw stored bytes to stdout; redirect them to a file.
vfs-find reports which loose file or archive entry the original would open.
ini-crc recomputes the INI CRC the engine uses to compare game data.
object-coverage reports how much of the Object directory the port parses.";

fn open_vfs(args: &[std::ffi::OsString], base: usize) -> std::io::Result<FileSystem> {
    let base = args.get(base).map(std::path::Path::new);
    let system = FileSystem::open(std::path::Path::new(&args[1]), base)?;
    for (path, error) in system.skipped() {
        eprintln!("skipped {}: {error}", path.display());
    }
    Ok(system)
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let mut stdout = io::stdout().lock();
    match args.first().and_then(|s| s.to_str()) {
        Some("rng") if args.len() == 3 => {
            let seed = args[1].to_str().ok_or("Invalid seed")?.parse::<u32>()?;
            let count = args[2].to_str().ok_or("Invalid count")?.parse::<usize>()?;
            if count > 1_000_000 {
                return Err("Count must be at most 1000000".into());
            }
            let mut random = Random::new(seed);
            for _ in 0..count {
                writeln!(stdout, "{:08x}", random.next_u32())?;
            }
        }
        Some("big-list") if args.len() == 2 => {
            let archive = Archive::open(std::fs::File::open(&args[1])?)?;
            writeln!(
                stdout,
                "BIGF\t{} bytes\t{} entries",
                archive.length(),
                archive.entries().len()
            )?;
            writeln!(stdout, "index\toffset\tsize\tname (ASCII escaped)")?;
            for (index, entry) in archive.entries().iter().enumerate() {
                writeln!(
                    stdout,
                    "{index}\t{}\t{}\t{}",
                    entry.offset,
                    entry.size,
                    entry.escaped_name()
                )?;
            }
        }
        Some("big-read") if args.len() == 3 => {
            let index = args[2]
                .to_str()
                .ok_or("Invalid entry index")?
                .parse::<usize>()?;
            let mut archive = Archive::open(std::fs::File::open(&args[1])?)?;
            archive.copy_stored(index, &mut stdout)?;
        }
        Some("vfs-find") if (3..=4).contains(&args.len()) => {
            let system = open_vfs(&args, 3)?;
            match system.resolve(args[2].as_encoded_bytes())? {
                None => return Err("Not found".into()),
                Some(Source::Loose(path)) => writeln!(stdout, "loose\t{}", path.display())?,
                Some(Source::Archive { archive, entry }) => {
                    let path = system.archives().nth(archive).unwrap();
                    let record = system.archive_entry(archive, entry).unwrap();
                    writeln!(
                        stdout,
                        "archive\t{}\t{entry}\t{}\t{}\t{}",
                        path.display(),
                        record.offset,
                        record.size,
                        record.escaped_name()
                    )?;
                }
            }
        }
        Some("vfs-read") if (3..=4).contains(&args.len()) => {
            let mut system = open_vfs(&args, 3)?;
            if system
                .copy(args[2].as_encoded_bytes(), &mut stdout)?
                .is_none()
            {
                return Err("Not found".into());
            }
        }
        Some("ini-crc") if (2..=3).contains(&args.len()) => {
            let report = engine_ini_crc(&mut open_vfs(&args, 2)?)?;
            for name in &report.files {
                writeln!(stdout, "file\t{}", String::from_utf8_lossy(name))?;
            }
            writeln!(
                stdout,
                "after GameData, Water, Weather\t{:08X}",
                report.after_weather
            )?;
            writeln!(stdout, "after Object\t{:08X}", report.after_objects)?;
            writeln!(stdout, "INI CRC\t{:08X}", report.total)?;
        }
        Some("object-coverage") if (2..=3).contains(&args.len()) => {
            let report = object_coverage(&mut open_vfs(&args, 2)?)?;
            let report = report.map_err(|error| format!("before the Object directory: {error}"))?;
            writeln!(
                stdout,
                "parsed\t{} of {} blocks",
                report.parsed, report.blocks
            )?;
            for (name, error, header) in &report.errors {
                let name = String::from_utf8_lossy(name);
                writeln!(stdout, "error\t{name}:{}\t{header}\t{error:?}", error.line)?;
            }
            let mut stopped: Vec<_> = report.not_ported.iter().collect();
            stopped.sort_by_key(|&(detail, count)| (std::cmp::Reverse(*count), detail));
            for (detail, count) in stopped {
                writeln!(stdout, "stopped\t{count}\t{detail}")?;
            }
            let mut uses: Vec<_> = report.unported_uses.iter().collect();
            uses.sort_by_key(|&(module, count)| (std::cmp::Reverse(*count), module));
            for ((module, data), count) in uses {
                writeln!(stdout, "unported\t{count}\t{module}\t{data}")?;
            }
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}
