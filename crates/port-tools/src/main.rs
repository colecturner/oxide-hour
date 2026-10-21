use iron_dunes_core::random::Random;
use iron_dunes_formats::big::Archive;
use std::io::{self, Write};

const USAGE: &str = "\
Usage:
  iron-dunes-tools rng <u32 seed> <count up to 1000000>
  iron-dunes-tools big-list <archive.big>
  iron-dunes-tools big-read <archive.big> <entry index>

big-read writes raw stored bytes to stdout; redirect it to a file.";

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
