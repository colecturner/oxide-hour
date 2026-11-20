// Based on EA's MainMenu.cpp (the multiplayer drop-down), LanLobbyMenu.cpp,
// LanGameOptionsMenu.cpp, LANAPICallbacks.cpp and LANGameInfo.cpp
// (`LANDisplayGameList`), and the Menus/LanLobbyMenu.wnd and
// LanGameOptionsMenu.wnd layouts (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! [`run_lan`]: the logic thread's LAN game, with its desync, disconnect,
//! rejoin and chat hooks into the shell.

use super::*;

/// The logic thread's LAN game:
/// [`oxide_hour_tools::lan_game::run_lan_game_with`] with the shell's frame
/// callback (which must not pace: the network does), its desync,
/// disconnects and rejoins shown, its chat carried and its summary as a
/// skirmish's.
///
/// Not in retail: the game is recorded for a rejoin
/// ([`lan_rejoin::RejoinRecord`]) while it runs and the record deleted
/// when it ends; after "Rejoin last game" this rejoins the recorded game
/// with `rejoin_lan_game_with` instead, the shell showing
/// [`catch_up_text`] while the game re-simulates.
pub fn run_lan<F>(
    paths: &InstallPaths,
    start: &LanGameStart,
    mut on_frame: F,
) -> io::Result<ScenarioSummary>
where
    F: FnMut(&mut LiveFrame<'_, '_>) -> io::Result<bool>,
{
    use oxide_hour_net::connection_manager::NetEvent;
    use oxide_hour_tools::lan_game::{
        lan_checksums, rejoin_lan_game_with, run_lan_game_with, LanFrame, LanGameEvent,
        LanGameOptions,
    };
    let rejoin = REJOIN_PENDING.swap(false, Ordering::SeqCst);
    set_desync(None);
    game_chat(|chat| *chat = GameChat::new());
    net_status(|s| {
        *s = NetStatus::for_game(start);
        s.catching_up = rejoin;
    });
    lan_overlay::begin_game();
    let mut driver = lan_auto::GameDriver::new(start, rejoin);
    let mut options = driver
        .as_ref()
        .map_or_else(LanGameOptions::default, lan_auto::GameDriver::options);
    options.build_checksums = BUILD_CRCS
        .lock()
        .ok()
        .and_then(|c| *c)
        .or_else(|| lan_checksums(paths).ok())
        .unwrap_or((0, 0));
    let record_path = lan_rejoin::record_path();
    let mut record = lan_rejoin::RejoinRecord::new(start, lan_rejoin::unix_now());
    let save = |record: &lan_rejoin::RejoinRecord| {
        if let Some(path) = &record_path {
            if let Err(e) = record.save(path) {
                eprintln!("lan: the rejoin record was not saved: {e}");
            }
        }
    };
    let can_rejoin = start.capabilities.has(CAP_REJOIN);
    if can_rejoin {
        save(&record);
    }
    let mut last_saved = Instant::now();
    let mut called = false;
    // A test knob, `OXIDE_HOUR_LAN_PERTURB=<slot>:<frame>`: that slot's
    // logic draws one extra random number before that frame, a deliberate
    // desync (for desync recovery's banner in `tools/lan_two_viewers.sh`).
    let perturb = oxide_hour_core::env::var("OXIDE_HOUR_LAN_PERTURB")
        .ok()
        .and_then(|v| {
            let (slot, frame) = v.split_once(':')?;
            Some((
                slot.trim().parse::<i32>().ok()?,
                frame.trim().parse::<u32>().ok()?,
            ))
        })
        .filter(|&(slot, _)| slot == start.local_slot)
        .map(|(_, frame)| frame);
    // Its pair, `OXIDE_HOUR_LAN_FAIL_RESTORE=<slot>`: that slot's restore of
    // the host's state fails, so the desync is never recovered.
    if oxide_hour_core::env::var("OXIDE_HOUR_LAN_FAIL_RESTORE")
        .ok()
        .and_then(|v| v.trim().parse::<i32>().ok())
        == Some(start.local_slot)
    {
        options.fail_restore = true;
    }
    eprintln!(
        "lan: {} with the {:?} profile, capabilities {:#x}",
        if rejoin { "rejoining" } else { "starting" },
        start.net_profile,
        start.capabilities.0
    );
    let mut callback = |frame: &mut LanFrame<'_, '_, '_>| -> io::Result<bool> {
        if !called {
            called = true;
            net_status(|s| s.catching_up = false);
            let line = profile_text(start.capabilities);
            game_chat(|chat| chat.add_line(line, NET_LINE_COLOUR, Instant::now()));
        }
        game_chat(|chat| chat.active = true);
        lan_overlay::observe(frame.network);
        lan_overlay::observe_recovery(frame.recovery);
        if can_rejoin && last_saved.elapsed() >= lan_rejoin::ALIVE_EVERY {
            last_saved = Instant::now();
            record.alive = lan_rejoin::unix_now();
            save(&record);
        }
        for event in &frame.events {
            match event {
                LanGameEvent::CrcMismatch(desync) => {
                    eprintln!(
                        "lan: desync detected at frame {} (our CRC frame {:?}): {:?}",
                        desync.frame, desync.crc_frame, desync.crcs
                    );
                    set_desync(Some(desync.frame));
                }
                LanGameEvent::Recovery(event) => {
                    use oxide_hour_net::recovery::RecoveryEvent;
                    eprintln!("lan: resync: {event:?}");
                    let line = match event {
                        RecoveryEvent::Done { frame, .. } => {
                            set_desync(None);
                            RESYNCED.store(true, Ordering::SeqCst);
                            Some(format!("Resynced from the host at frame {frame}"))
                        }
                        RecoveryEvent::Failed { failure, .. } => Some(format!(
                            "Resync failed: {}",
                            oxide_hour_tools::lan_recovery::failure_text(*failure)
                        )),
                        _ => None,
                    };
                    if let Some(line) = line {
                        game_chat(|chat| chat.add_line(line, NET_LINE_COLOUR, Instant::now()));
                    }
                }
                LanGameEvent::Net(NetEvent::Chat {
                    from_slot,
                    name,
                    text,
                    player_mask,
                }) => {
                    let shown = show_game_chat(
                        frame.live,
                        start.local_slot,
                        *from_slot,
                        name,
                        text,
                        *player_mask,
                    );
                    eprintln!("lan: chat from slot {from_slot}: {shown:?}");
                    if let (Some(driver), Some(line)) = (&mut driver, shown) {
                        driver.game_chat(*from_slot, &line);
                    }
                }
                LanGameEvent::Net(event) => {
                    // The disconnect screen's countdown and votes come
                    // with every idle call; they are not worth a log line.
                    if !matches!(
                        event,
                        NetEvent::DisconnectPlayerTimeout { .. } | NetEvent::DisconnectVotes { .. }
                    ) {
                        eprintln!("lan: {event:?}");
                    }
                    if let Some(line) = net_status(|s| s.event(event)).flatten() {
                        eprintln!("lan: {line}");
                        game_chat(|chat| chat.add_line(line, NET_LINE_COLOUR, Instant::now()));
                    }
                    if let Some(driver) = &mut driver {
                        driver.net_event(event);
                    }
                }
            }
        }
        // What was typed goes out as `TheNetwork->sendChat`, also while
        // the game is frozen.
        let outgoing = game_chat(|chat| std::mem::take(&mut chat.outgoing)).unwrap_or_default();
        for (line, scope) in outgoing {
            let mask = chat_mask(frame.live, scope);
            frame.network.send_chat(line, mask);
        }
        // An idle call (the game frozen, waiting on the network) only
        // carries events: no frame for the window, the bot or the cap.
        if frame.idle {
            return Ok(true);
        }
        if let Some(driver) = &mut driver {
            if !driver.before(frame.live) {
                return Ok(false);
            }
        }
        if perturb == Some(frame.live.ctx.frame) {
            // The desync test knob: one extra logic random draw here.
            eprintln!(
                "lan: perturbing the logic at frame {}",
                frame.live.ctx.frame
            );
            frame.live.ctx.random.next_u32();
        }
        let go = on_frame(frame.live)?;
        if let (true, Some(driver)) = (go, &mut driver) {
            driver.after(frame.live)?;
        }
        Ok(go)
    };
    let summary = if rejoin {
        rejoin_lan_game_with(paths, start, &options, &mut callback)
    } else {
        run_lan_game_with(paths, start, &options, &mut callback)
    };
    game_chat(|chat| *chat = GameChat::new());
    net_status(|s| *s = NetStatus::new());
    lan_overlay::end_game();
    let summary = match summary {
        // A rejoin refused or unreachable: back to the lobby, which says
        // why; the record stays while it is recent, for another try.
        Err(e) if rejoin && !called => {
            eprintln!("lan: the rejoin failed: {e}");
            if let Ok(mut failed) = REJOIN_FAILED.lock() {
                *failed = Some(e.to_string());
            }
            return Ok(ScenarioSummary {
                map_name: String::from_utf8_lossy(&start.game.map).into_owned(),
                object_count: 0,
                player_count: 0,
                frames_run: 0,
                stop: None,
            });
        }
        other => other,
    };
    // The game is over (or failed in this process): nothing to rejoin.
    if let Some(path) = &record_path {
        let _ = std::fs::remove_file(path);
    }
    let summary = summary?;
    if let Some(desync) = &summary.desync {
        eprintln!("lan: the game desynced at frame {}", desync.frame);
    }
    let files = last_game_lines(
        summary.replay.as_deref(),
        summary.record_error.as_deref(),
        summary.desync_report.as_deref(),
    );
    for (line, _) in &files {
        eprintln!("lan: {line}");
    }
    if let Ok(mut last) = LAST_GAME_FILES.lock() {
        *last = files;
    }
    if let Some(driver) = &driver {
        driver.finish(&summary, start.local_slot)?;
    }
    Ok(ScenarioSummary {
        map_name: summary.map_name,
        object_count: 0,
        player_count: start.game.slots.iter().filter(|s| s.is_occupied()).count(),
        frames_run: summary.frames_run,
        stop: summary.stop,
    })
}
