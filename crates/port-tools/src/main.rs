use oxide_hour_core::random::Random;
use oxide_hour_data::coverage::object_coverage;
use oxide_hour_formats::big::Archive;
use oxide_hour_formats::ini::engine_ini_crc;
use oxide_hour_formats::vfs::{FileSystem, Source};
use std::io::{self, Write};

mod pack_cmd;

const USAGE: &str = "\
Usage:
  oxide-hour-tools rng <u32 seed> <count up to 1000000>
  oxide-hour-tools big-list <archive.big>
  oxide-hour-tools big-read <archive.big> <entry index>
  oxide-hour-tools vfs-find <game dir> <name> [base game dir]
  oxide-hour-tools vfs-read <game dir> <name> [base game dir]
  oxide-hour-tools ini-crc <game dir> [base game dir]
  oxide-hour-tools object-coverage <game dir> [base game dir]
  oxide-hour-tools replay <replay.rep> [--crc-dump <dir>] [--rng-log <file>] [--until <frame>]
      [--save-at <frame>:<file>] [--resume-from <file>]
  oxide-hour-tools mission-crcs <map path> <frames> [--high-lod] [--difficulty easy|normal|hard] [--general N]
  oxide-hour-tools lan-selftest [frames] [--perturb <peer 0|1> <frame>] [--surrender <peer 0|1> <frame>] [--replays <dir>]
  oxide-hour-tools desync-diff <reportA> <reportB>
  oxide-hour-tools lan-soak [--peers 2-8] [--computers <n>] [--frames <n>]
                           [--profile lan|vpn|bad|lossy|home-wifi] [--net retail|enhanced]
                           [--slow-peer <p>[:lan|vpn|bad]] [--kill <p>@<frame>] [--rejoin-after <s>]
                           [--rejoin-replay | --rejoin-bad-snapshot] [--rejoin-hold <s>]
                           [--rejoin-stall <s>[@<bytes>]]
                           [--hiccup <p>@<frame>:<ms>] [--client-cost <p>:<ms>]
                           [--display-fps <fps>|auto]
                           [--mod-dir <dir>] [--map <name>] [--seed <n>] [--ip-base <n>] [--clock-scale <n>]
                           [--watchdog <s>] [--mesh | --force-mesh | --no-mesh] [--block <from>><to>[@<s>]]
                           [--leave <p>@<frame>[:quit|exit]]
                           [--report <file>]
  oxide-hour-tools lan-doctor [--lan-ip A.B.C.D] [--listen <seconds>]
  oxide-hour-tools pack <game dir> <out.idpk> [base game dir]
  oxide-hour-tools pack-check <game dir> <pack.idpk> [base game dir]
  oxide-hour-tools embed-pack <program> <pack.idpk> <out program>
  oxide-hour-tools glb-to-w3d <model.glb> <out dir> [name] [scale] [max texture side]
  (OXIDE_HOUR_INSTALL names the game; --until is inclusive)

big-read and vfs-read write raw stored bytes to stdout; redirect them to a file.
vfs-find reports which loose file or archive entry the original would open.
ini-crc recomputes the INI CRC the engine uses to compare game data.
object-coverage reports how much of the Object directory the port parses.
mission-crcs starts a campaign or challenge map as the debug build's -file
does (single player, normal difficulty unless --difficulty says otherwise,
seed 0, no current campaign unless --general N makes challenge general N's
campaign current at this map's mission, as the challenge menu does, no input)
and prints \"frame CRC\" for frames 1..frames, to compare with
tools/mission_oracle.sh through tools/craft_compare.py. Removable map fluff
is client-only, as at the oracle's static LOD; --high-lod keeps it in the
logic, as a High static LOD does.
replay --crc-dump writes DebugFrame_%06d.txt for each CRC frame in the
community build's frame:index text format. replay --rng-log writes every
game-logic random draw in the community build's DEBUG_RANDOM_LOGIC format.
lan-selftest runs two bot-driven LAN peers over 127.0.0.1/127.0.0.2:8088 in
lockstep and compares their CRCs and commands (default 10000 frames);
--surrender has that peer surrender on that frame, which ends the game;
--replays records each peer's replay (and desync report) in <dir>/peer<N>.
Every LAN game records LastReplay.rep and a LAN_<date>_<time>_<map>.rep
copy in the replay directory, and on a desync writes a report beside them.
desync-diff compares two peers' desync reports: the first object (ID and
template) and field whose CRC dump differs, and how many differ.
lan-soak runs bot-driven human peers (default 2; above four on Twilight
Flame) and brutal computers (default none) over a simulated link (default
vpn: 40+-30 ms one way, 1% loss, duplicates, reordering, 1 Mbit/s; lan is
1 ms, bad is 75+-60 ms, 4% loss, 256 kbit/s and 600 ms dropouts; lossy and
home-wifi are the older soak links) under the enhanced profile (--net), for
9000 frames, and reports per peer: frame rate, stalls, where the waiting
went (each slot's commands, pacing, the disconnect screen), run-ahead,
command latency from order to execution, resends, traffic, desyncs and
recoveries; then one SOAK key=value line. --slow-peer puts one peer behind
another link both ways. --kill has that peer's process die before that
frame and rejoin after --rejoin-after seconds (default 3), loading the
survivor's snapshot; --rejoin-replay re-simulates from the survivor's command
log instead, and --rejoin-bad-snapshot fails the snapshot's check so the
rejoiner falls back to re-simulating. The rejoin's TCP connection crosses
the simulated link too (delayed, throttled, and stalled by its loss and
dropouts); --rejoin-stall also stalls the first survivor's stream for that many
seconds once that many bytes (default 1000000) are through, and
--rejoin-hold has the caught-up rejoiner wait that long before it plays on
(as a slow re-simulation does). --hiccup freezes
that peer's client for that many milliseconds before that frame;
--client-cost has that peer's client spend that many milliseconds on
every frame (a slow machine drawing a busy battle).
--watchdog fails the soak when no peer's frame advances for that many seconds
(default 30; 0 never).
--display-fps sets the display frame rate each peer reports to the network
(default 60, as the self test; auto estimates it from each frame's work, as
play does). --mod-dir plays
the mod (ShockWave). --map plays maps\\<name>\\<name>.map instead of the
default. --seed varies the game seed and the links' random
streams, so a run can be repeated; --ip-base N uses 127.0.N.x, so soaks can
run side by side. --clock-scale N runs the network clock N times faster
than real time (default 1; above it the logic's CPU time counts N times
against the frame clock, which the cpu column shows). It fails on a logic error, an unrecovered desync, peers
disagreeing, or a failed rejoin.
lan-doctor checks what a LAN game needs from this machine: the IPv4
interfaces, the address the lobby advertises, UDP 8086 and 8088, a broadcast
probe and a short lobby that lists every other lobby it hears (default 3 s),
and prints a firewall hint; it fails when a port is taken or no address
is found. Run it with no lobby or game open.
pack writes the profile (OXIDE_HOUR_PROFILE / OXIDE_HOUR_MOD_DIR over the
install) as one content pack; OXIDE_HOUR_PACK=<file> or
OXIDE_HOUR_PROFILE=pack:<file> then runs every tool from it alone.
pack-check proves each name reads the same bytes from both. embed-pack
appends a pack to a program, which then mounts it at startup unless
<program>.idpk sits beside it.
glb-to-w3d converts the port's own Blender-made secret unit (binary glTF,
one skin) into W3D: <name>.w3d (hierarchy, HLod, skin meshes),
<name>_<ANIM>.w3d per action and Targa textures (default name IDTectonyx,
3.3 units a metre, textures halved to at most 1024). Its output is
committed; nothing converts at build or run time.";

fn open_vfs(args: &[std::ffi::OsString], base: usize) -> std::io::Result<FileSystem> {
    let base = args.get(base).map(std::path::Path::new);
    // OXIDE_HOUR_PROFILE / OXIDE_HOUR_MOD_DIR lay a mod over the named install.
    let profile = oxide_hour_tools::headless::profile_from_env()?;
    let system = profile.open(std::path::Path::new(&args[1]), base)?;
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
                Some(Source::PackedLoose(index)) => writeln!(stdout, "packed loose\t{index}")?,
                Some(Source::Builtin(index)) => writeln!(stdout, "built in\t{index}")?,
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
        Some("pack") if (3..=4).contains(&args.len()) => {
            let mut system = open_vfs(&args, 3)?;
            let base = args.get(3).map(std::path::Path::new);
            // A mod profile also gets the stock game as a second view, so a
            // program with this pack can run either.
            let mut stock = if system.is_pack() || system.mod_dirs().is_empty() {
                None
            } else {
                Some(
                    oxide_hour_formats::vfs::GameProfile::Stock
                        .open(std::path::Path::new(&args[1]), base)?,
                )
            };
            let line = pack_cmd::pack(
                &mut system,
                stock.as_mut(),
                std::path::Path::new(&args[2]),
                base,
            )?;
            writeln!(stdout, "{line}")?;
        }
        Some("pack-check") if (3..=4).contains(&args.len()) => {
            let mut install = open_vfs(&args, 3)?;
            let mut pack = FileSystem::open_pack(std::path::Path::new(&args[2]))?;
            let checked = pack_cmd::check(&mut install, &mut pack)?;
            writeln!(stdout, "pack-check\tok\t{checked} names")?;
        }
        Some("embed-pack") if args.len() == 4 => {
            let start = pack_cmd::embed(
                std::path::Path::new(&args[1]),
                std::path::Path::new(&args[2]),
                std::path::Path::new(&args[3]),
            )?;
            writeln!(stdout, "embed-pack\tpack at {start}")?;
        }
        Some("glb-to-w3d") if (3..=6).contains(&args.len()) => {
            let name = args.get(3).and_then(|s| s.to_str()).unwrap_or("IDTectonyx");
            let scale = match args.get(4).and_then(|s| s.to_str()) {
                Some(s) => s.parse().map_err(|e| format!("scale: {e}"))?,
                None => 3.3,
            };
            let max = match args.get(5).and_then(|s| s.to_str()) {
                Some(s) => s.parse().map_err(|e| format!("max texture: {e}"))?,
                None => 1024,
            };
            let report = oxide_hour_tools::glb_to_w3d::run(
                std::path::Path::new(&args[1]),
                std::path::Path::new(&args[2]),
                name,
                scale,
                max,
            )?;
            write!(stdout, "{report}")?;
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
        Some("replay") if args.len() >= 2 => {
            let paths = oxide_hour_tools::headless::InstallPaths::from_env()?;
            let user_data_root = oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_CORPUS")
                .map(std::path::PathBuf::from)
                .filter(|root| root.join("Maps").is_dir());
            let mut frames = oxide_hour_core::env::var("OXIDE_HOUR_REPLAY_FRAMES")
                .ok()
                .and_then(|value| value.parse().ok());
            let mut crc_dump = None;
            let mut rng_log = None;
            let mut index = 2;
            while index < args.len() {
                match args[index].to_str() {
                    Some("--crc-dump") => {
                        index += 1;
                        let dir = args.get(index).ok_or("--crc-dump needs a directory")?;
                        crc_dump = Some(std::path::PathBuf::from(dir));
                    }
                    Some("--rng-log") => {
                        index += 1;
                        let file = args.get(index).ok_or("--rng-log needs a file")?;
                        rng_log = Some(std::path::PathBuf::from(file));
                    }
                    Some("--until") => {
                        index += 1;
                        let until = args
                            .get(index)
                            .and_then(|value| value.to_str())
                            .ok_or("--until needs a frame number")?
                            .parse::<u32>()?;
                        frames = Some(until.saturating_add(1));
                    }
                    // A checkpoint: write the logic snapshot before frame
                    // FRAME runs, and stop there unless `--until` follows.
                    Some("--save-at") => {
                        index += 1;
                        let spec = args
                            .get(index)
                            .and_then(|value| value.to_str())
                            .ok_or("--save-at needs FRAME:FILE")?;
                        let (frame, _) =
                            spec.split_once(':').ok_or("--save-at needs FRAME:FILE")?;
                        frames = Some(frame.parse::<u32>()?.saturating_add(1));
                        std::env::set_var("OXIDE_HOUR_REPLAY_SAVE_AT", spec);
                    }
                    // Carry on from a checkpoint `--save-at` wrote for this
                    // replay, with the usual CRC, dump and trace options.
                    Some("--resume-from") => {
                        index += 1;
                        let file = args.get(index).ok_or("--resume-from needs a file")?;
                        std::env::set_var("OXIDE_HOUR_REPLAY_LOAD", file);
                    }
                    _ => return Err(USAGE.into()),
                }
                index += 1;
            }
            let options = oxide_hour_tools::replay::ReplayOptions {
                frames,
                user_data_root,
                crc_dump,
                rng_log,
                continue_on_mismatch: false,
            };
            let summary = oxide_hour_tools::replay::run_replay(
                &paths,
                std::path::Path::new(&args[1]),
                &options,
            )?;
            writeln!(stdout, "map\t{}", summary.map_name)?;
            writeln!(stdout, "commands\t{}", summary.command_count)?;
            writeln!(stdout, "frames\t{}", summary.frames_run)?;
            if let Some(value) = summary.crc_frame_0 {
                writeln!(stdout, "crc frame 0\t{value:08X}")?;
            }
            if let Some(value) = summary.crc_frame_100 {
                writeln!(stdout, "crc frame 100\t{value:08X}")?;
            }
            writeln!(stdout, "crc checks\t{}", summary.crc_checks)?;
            writeln!(
                stdout,
                "crc groups unchecked\t{}",
                summary.crc_groups_unchecked
            )?;
            if let Some(check) = &summary.crc_mismatch {
                writeln!(
                    stdout,
                    "CRC MISMATCH computed frame {}\trecorded frame {}\tplayer {}\texpected {:08X}\tactual {:08X}",
                    check.computed_frame,
                    check.recorded_frame,
                    check.player,
                    check.expected,
                    check.actual
                )?;
                for (section, value) in &check.sections {
                    writeln!(stdout, "section\t{section}\t{value:08X}")?;
                }
            }
            if let Some(mismatch) = summary.fifo_mismatch {
                writeln!(
                    stdout,
                    "CRCInfo mismatch at frame {}\tcomputed {:08X}\trecorded {:08X}\tplayer {}",
                    mismatch.frame, mismatch.computed, mismatch.recorded, mismatch.player
                )?;
            }
            if let Some((frame, error)) = &summary.stop {
                writeln!(stdout, "stopped\tframe {frame}\t{error}")?;
            }
        }
        Some("mission-crcs") if (3..=8).contains(&args.len()) => {
            let frames: u32 = args[2]
                .to_str()
                .and_then(|text| text.parse().ok())
                .ok_or("frames must be a number")?;
            let map = args[1].to_string_lossy().into_owned();
            // The oracle's static LOD is below High, so removable fluff is
            // client-only; --high-lod keeps it as logic objects.
            // --difficulty easy|normal|hard is MSG_NEW_GAME's difficulty, as
            // the oracle's OXIDE_HOUR_MISSION_DIFFICULTY patches it.
            let mut high_lod = false;
            let mut difficulty = None;
            // --general N is ChallengeMenu's setGeneralCampaign(N), as the
            // oracle's OXIDE_HOUR_CHALLENGE_GENERAL patches it in.
            let mut general = None;
            let mut rest = args[3..].iter().map(|a| a.to_str());
            while let Some(arg) = rest.next() {
                match arg {
                    Some("--high-lod") => high_lod = true,
                    Some("--general") => {
                        general = Some(
                            rest.next()
                                .flatten()
                                .and_then(|text| text.parse::<usize>().ok())
                                .ok_or(USAGE)?,
                        );
                    }
                    Some("--difficulty") => {
                        difficulty = Some(match rest.next().flatten() {
                            Some("easy") => 0,
                            Some("normal") => 1,
                            Some("hard") => 2,
                            _ => return Err(USAGE.into()),
                        });
                    }
                    _ => return Err(USAGE.into()),
                }
            }
            let options = oxide_hour_tools::headless::SinglePlayerOptions {
                crc_interval: Some(1),
                force_fluff_to_prop: !high_lod,
                map_file_difficulty: difficulty,
                map_file_general: general,
            };
            let paths = oxide_hour_tools::headless::InstallPaths::from_env()?;
            oxide_hour_logic::dispatch::misc::reset_crc_info(0);
            // OXIDE_HOUR_MISSION_DUMP=dir:from:until writes the community
            // build's DebugFrame_%06d.txt object CRC lines for those frames,
            // as `replay --crc-dump` does.
            let dump = oxide_hour_core::env::var("OXIDE_HOUR_MISSION_DUMP")
                .ok()
                .and_then(|spec| {
                    let mut parts = spec.rsplitn(3, ':');
                    let until: u32 = parts.next()?.parse().ok()?;
                    let from: u32 = parts.next()?.parse().ok()?;
                    Some((std::path::PathBuf::from(parts.next()?), from, until))
                });
            if let Some((dir, _, _)) = &dump {
                std::fs::create_dir_all(dir)?;
            }
            // OXIDE_HOUR_MISSION_RNG_LOG=file writes every game-logic random
            // draw, as `replay --rng-log` does, from the start of the game.
            if let Some(path) = oxide_hour_core::env::var_os("OXIDE_HOUR_MISSION_RNG_LOG") {
                oxide_hour_core::random::install_logic_rng_log(std::fs::File::create(path)?);
                oxide_hour_core::random::set_logic_rng_frame(0);
            }
            let mut printed = 0usize;
            let mut out = io::BufWriter::new(&mut stdout);
            let summary = oxide_hour_tools::headless::run_map_file_game(
                &paths,
                map.as_bytes(),
                options,
                |frame| {
                    use oxide_hour_logic::logic_crc::{set_crc_debug, take_crc_debug, CrcDebug};
                    if let Some((dir, from, until)) = &dump {
                        if let Some(debug) = take_crc_debug() {
                            if !debug.lines.is_empty() {
                                oxide_hour_tools::replay::write_crc_debug_frame(dir, &debug)?;
                            }
                        }
                        let at = frame.ctx.frame;
                        if at >= *from && at <= *until {
                            let mut debug = CrcDebug::new(at);
                            debug.object_headers =
                                oxide_hour_tools::replay::crc_object_headers(frame.list, frame.ctx);
                            debug.partition_cells = true;
                            set_crc_debug(Some(debug));
                        }
                    }
                    let history = oxide_hour_logic::dispatch::misc::crc_history();
                    for (at, value) in history.iter().skip(printed) {
                        // A solo DEBUG_CRC build logs frames from 1.
                        if *at >= 1 {
                            writeln!(out, "{at} {value:08X}")?;
                        }
                    }
                    printed = history.len();
                    // Retail tags the next update's draws with the frame before it.
                    oxide_hour_core::random::set_logic_rng_frame(frame.ctx.frame);
                    Ok(frame.ctx.frame <= frames)
                },
            )?;
            out.flush()?;
            oxide_hour_core::random::take_logic_rng_log();
            if let Some((frame, error)) = &summary.stop {
                eprintln!("stopped\tframe {frame}\t{error}");
            }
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
        Some("lan-doctor") => {
            use oxide_hour_tools::lan_doctor::{run, DoctorOptions, Level};
            let mut options = DoctorOptions::default();
            let mut rest = args[1..].iter().map(|a| a.to_str().unwrap_or(""));
            while let Some(arg) = rest.next() {
                match arg {
                    "--lan-ip" => options.advertised = Some(rest.next().ok_or(USAGE)?.parse()?),
                    "--listen" => {
                        let secs: f64 = rest.next().ok_or(USAGE)?.parse()?;
                        options.listen = std::time::Duration::from_secs_f64(secs.clamp(0.2, 60.0));
                    }
                    _ => return Err(USAGE.into()),
                }
            }
            let report = run(&options);
            for line in report.lines() {
                writeln!(stdout, "{line}")?;
            }
            if report.findings.iter().any(|f| f.level == Level::Fail) {
                return Err("lan-doctor found a problem".into());
            }
        }
        Some("lan-selftest") => {
            use oxide_hour_tools::lan_game::{run_two_peer_selftest, SelfTestOptions};
            let mut test = SelfTestOptions::default();
            let mut rest = args[1..].iter().map(|a| a.to_str().unwrap_or(""));
            while let Some(arg) = rest.next() {
                if arg == "--perturb" {
                    let peer = rest.next().ok_or(USAGE)?.parse::<usize>()?;
                    let frame = rest.next().ok_or(USAGE)?.parse::<u32>()?;
                    test.perturb = Some((peer.min(1), frame));
                } else if arg == "--replays" {
                    test.options.replay_dir = Some(rest.next().ok_or(USAGE)?.into());
                } else if arg == "--surrender" {
                    let peer = rest.next().ok_or(USAGE)?.parse::<usize>()?;
                    let frame = rest.next().ok_or(USAGE)?.parse::<u32>()?;
                    test.surrender = Some((peer.min(1), frame));
                } else {
                    test.frames = arg.parse()?;
                }
            }
            let paths = oxide_hour_tools::headless::InstallPaths::from_env()?;
            let started = std::time::Instant::now();
            let [a, b] = run_two_peer_selftest(&paths, &test)?;
            let elapsed = started.elapsed().as_secs_f64();
            for (name, peer) in [("A", &a), ("B", &b)] {
                writeln!(
                    stdout,
                    "peer {name}	frames {}	crc frames {}	checks {}	commands {}	desync {:?}	stop {:?}",
                    peer.frames_run,
                    peer.crc_history.len(),
                    peer.crc_checks.len(),
                    peer.executed.len(),
                    peer.desync,
                    peer.stop
                )?;
            }
            let same_crcs = a.crc_history == b.crc_history;
            let same_commands = a.executed == b.executed;
            writeln!(
                stdout,
                "wall {elapsed:.1}s	same crcs {same_crcs}	same commands {same_commands}"
            )?;
            let ok = match test.perturb {
                None => same_crcs && a.desync.is_none() && b.desync.is_none(),
                Some(_) => {
                    a.desync.is_some()
                        && a.desync.as_ref().map(|d| d.frame) == b.desync.as_ref().map(|d| d.frame)
                }
            };
            if !ok {
                return Err("lan-selftest failed".into());
            }
        }
        Some("desync-diff") if args.len() == 3 => {
            use oxide_hour_tools::desync_report::{diff_text, DesyncReport};
            let a = DesyncReport::parse(&std::fs::read_to_string(&args[1])?)?;
            let b = DesyncReport::parse(&std::fs::read_to_string(&args[2])?)?;
            write!(stdout, "{}", diff_text(&a, &b))?;
        }
        Some("lan-soak") => {
            use oxide_hour_net::link_sim::LinkSpec;
            use oxide_hour_net::profile::NetProfile;
            use oxide_hour_tools::lan_soak::{report, run_soak, SoakOptions};
            let link_named = |name: &str| -> Option<LinkSpec> {
                LinkSpec::preset(name).or_else(|| oxide_hour_tools::lan_game::soak_link(name))
            };
            let mut soak = SoakOptions::default();
            let mut report_path = None;
            let mut rest = args[1..].iter().map(|a| a.to_str().unwrap_or(""));
            while let Some(arg) = rest.next() {
                match arg {
                    "--peers" | "--humans" => soak.peers = rest.next().ok_or(USAGE)?.parse()?,
                    "--computers" => soak.computers = rest.next().ok_or(USAGE)?.parse()?,
                    "--frames" => soak.frames = rest.next().ok_or(USAGE)?.parse()?,
                    "--profile" | "--link" => {
                        let name = rest.next().ok_or(USAGE)?;
                        match name {
                            "retail" => soak.net_profile = NetProfile::Retail,
                            "enhanced" => soak.net_profile = NetProfile::Enhanced,
                            _ => soak.link = (name.to_owned(), link_named(name).ok_or(USAGE)?),
                        }
                    }
                    "--net" => {
                        soak.net_profile = match rest.next().ok_or(USAGE)? {
                            "retail" => NetProfile::Retail,
                            "enhanced" => NetProfile::Enhanced,
                            _ => return Err(USAGE.into()),
                        }
                    }
                    "--slow-peer" => {
                        let value = rest.next().ok_or(USAGE)?;
                        let (peer, name) = value.split_once(':').unwrap_or((value, "bad"));
                        soak.slow_peer = Some((peer.parse()?, link_named(name).ok_or(USAGE)?));
                    }
                    "--kill" => {
                        let value = rest.next().ok_or(USAGE)?;
                        let (peer, frame) = value.split_once('@').ok_or(USAGE)?;
                        soak.kill = Some((peer.parse()?, frame.parse()?));
                    }
                    "--hiccup" => {
                        let value = rest.next().ok_or(USAGE)?;
                        let (peer, rest_of) = value.split_once('@').ok_or(USAGE)?;
                        let (frame, ms) = rest_of.split_once(':').ok_or(USAGE)?;
                        soak.hiccup = Some((
                            peer.parse()?,
                            frame.parse()?,
                            std::time::Duration::from_millis(ms.parse()?),
                        ));
                    }
                    "--client-cost" => {
                        let value = rest.next().ok_or(USAGE)?;
                        let (peer, ms) = value.split_once(':').ok_or(USAGE)?;
                        soak.client_cost =
                            Some((peer.parse()?, std::time::Duration::from_millis(ms.parse()?)));
                    }
                    "--rejoin-replay" => soak.rejoin_snapshot = false,
                    "--rejoin-bad-snapshot" => soak.rejoin_bad_snapshot = true,
                    "--rejoin-stall" => {
                        let value = rest.next().ok_or(USAGE)?;
                        let (secs, bytes) = value.split_once('@').unwrap_or((value, "1000000"));
                        soak.rejoin_tcp_stall = Some(oxide_hour_net::link_sim::TcpStall {
                            after_bytes: bytes.parse()?,
                            length_ms: (secs.parse::<f64>()? * 1000.0) as u64,
                        });
                    }
                    "--rejoin-hold" => {
                        soak.rejoin_hold =
                            std::time::Duration::from_secs_f64(rest.next().ok_or(USAGE)?.parse()?)
                    }
                    "--rejoin-after" => {
                        soak.rejoin_after =
                            std::time::Duration::from_secs_f64(rest.next().ok_or(USAGE)?.parse()?)
                    }
                    "--mod-dir" => {
                        std::env::set_var("OXIDE_HOUR_MOD_DIR", rest.next().ok_or(USAGE)?)
                    }
                    "--map" => {
                        let name = rest.next().ok_or(USAGE)?;
                        soak.map = Some(format!("maps\\{name}\\{name}.map").into_bytes());
                    }
                    "--display-fps" => {
                        soak.display_fps = match rest.next().ok_or(USAGE)? {
                            "auto" => None,
                            fps => Some(fps.parse()?),
                        }
                    }
                    "--no-mesh" => soak.mesh = false,
                    "--mesh" => soak.mesh = true,
                    "--force-mesh" => {
                        soak.mesh = true;
                        soak.force_mesh = true;
                    }
                    "--leave" => {
                        let value = rest.next().ok_or(USAGE)?;
                        let (peer, rest_of) = value.split_once('@').ok_or(USAGE)?;
                        let (frame, mode) = rest_of.split_once(':').unwrap_or((rest_of, "quit"));
                        let mode = match mode {
                            "quit" => oxide_hour_tools::lan_game::LeaveMode::Quit,
                            "exit" => oxide_hour_tools::lan_game::LeaveMode::Exit,
                            _ => return Err(USAGE.into()),
                        };
                        soak.leave = Some((peer.parse()?, frame.parse()?, mode));
                    }
                    "--block" => {
                        let value = rest.next().ok_or(USAGE)?;
                        let (pair, after) = value.split_once('@').unwrap_or((value, "20"));
                        let (from, to) = pair.split_once('>').ok_or(USAGE)?;
                        soak.block = Some((
                            from.parse()?,
                            to.parse()?,
                            std::time::Duration::from_secs_f64(after.parse()?),
                        ));
                    }
                    "--seed" => soak.seed = rest.next().ok_or(USAGE)?.parse()?,
                    "--ip-base" => soak.ip_base = rest.next().ok_or(USAGE)?.parse()?,
                    "--clock-scale" => soak.clock_scale = rest.next().ok_or(USAGE)?.parse()?,
                    "--watchdog" => {
                        let seconds: f64 = rest.next().ok_or(USAGE)?.parse()?;
                        soak.watchdog =
                            (seconds > 0.0).then(|| std::time::Duration::from_secs_f64(seconds));
                    }
                    "--report" => report_path = Some(rest.next().ok_or(USAGE)?.to_owned()),
                    _ => soak.frames = arg.parse()?,
                }
            }
            if !(2..=8).contains(&soak.peers) {
                return Err("lan-soak: --peers is 2 to 8".into());
            }
            let paths = oxide_hour_tools::headless::InstallPaths::from_env()?;
            let result = run_soak(&paths, &soak)?;
            let text = report(&soak, &result);
            write!(stdout, "{text}")?;
            if let Some(path) = report_path {
                std::fs::write(path, &text)?;
            }
            if !result.ok {
                return Err("lan-soak failed".into());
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
