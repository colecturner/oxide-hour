//! The interface state a client shows its local player, as text, for
//! comparing clients (`tools/lan_ui_compare.sh`): every LAN client of one
//! game against the others, and each against the same game played back
//! headless as its slot (`oxide-hour-viewer ui-dump`).
//!
//! `OXIDE_HOUR_UI_DUMP=<file>` turns it on in `play` (a LAN game, a
//! skirmish or a `--replay`), `OXIDE_HOUR_UI_DUMP_EVERY=<n>` (default 30)
//! picks the frames. Each block is one logic frame's snapshot, as the
//! logic thread made it for the window: everything in it derives from
//! the logic and the local player, so two runs of one game agree line for
//! line unless a client path keys on something else. Images are left
//! out: their texture numbers follow the process's load order. The
//! `truth` line is the logic's own per-player state, the same for every
//! client, for the cross-checks. Every frame (not only the dumped ones)
//! also runs the draw checks (`draw_checks`), whose violations are
//! written as `dc` lines.

use super::draw_checks::Checker;
use super::{Loaders, Snapshot};
use oxide_hour_logic::object::ObjectId;
use oxide_hour_tools::headless::LiveFrame;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;

/// FNV-1a, for the long lists (draws, picks, shroud).
fn fnv(bytes: impl IntoIterator<Item = u8>) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn hash_ids(ids: &[ObjectId]) -> u64 {
    fnv(ids.iter().flat_map(|id| id.to_le_bytes()))
}

/// The dump file and the draw checks.
pub(super) struct UiDump {
    out: BufWriter<File>,
    every: u32,
    check: Checker,
    printed: usize,
}

impl UiDump {
    /// `OXIDE_HOUR_UI_DUMP` and `OXIDE_HOUR_UI_DUMP_EVERY`, when set.
    pub fn from_env() -> io::Result<Option<Self>> {
        let Some(path) = oxide_hour_core::env::var_os("OXIDE_HOUR_UI_DUMP") else {
            return Ok(None);
        };
        let every = oxide_hour_core::env::var("OXIDE_HOUR_UI_DUMP_EVERY")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|&n: &u32| n > 0)
            .unwrap_or(30);
        Self::create(Path::new(&path), every).map(Some)
    }

    pub fn create(path: &Path, every: u32) -> io::Result<Self> {
        Ok(Self {
            out: BufWriter::new(File::create(path)?),
            every,
            check: Checker::default(),
            printed: 0,
        })
    }

    /// One logic frame's snapshot, `shot`, as the client shows it.
    pub fn frame(
        &mut self,
        frame: &LiveFrame<'_, '_>,
        shot: &Snapshot,
        loaders: &Loaders,
    ) -> io::Result<()> {
        self.check.frame(frame, shot, loaders);
        let now = frame.ctx.frame;
        if !now.is_multiple_of(self.every) && self.check.failures.len() == self.printed {
            return Ok(());
        }
        let mut s = String::new();
        for v in &self.check.failures[self.printed..] {
            let _ = writeln!(s, "dc {v}");
        }
        self.printed = self.check.failures.len();
        if now.is_multiple_of(self.every) {
            block(&mut s, frame, shot, loaders);
        }
        self.out.write_all(s.as_bytes())?;
        self.out.flush()
    }

    fn finish(&mut self) -> io::Result<()> {
        writeln!(
            self.out,
            "end violations {} distinct {}",
            self.check.violations,
            self.check.failures.len()
        )?;
        self.out.flush()
    }
}

impl Drop for UiDump {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

/// The frame's lines.
fn block(s: &mut String, frame: &LiveFrame<'_, '_>, shot: &Snapshot, loaders: &Loaders) {
    let (list, ctx) = (&*frame.list, &*frame.ctx);
    let human = frame.human;
    let names = loaders.names.as_deref().unwrap_or_default();
    let _ = writeln!(s, "F {} local {human}", shot.frame);
    let _ = writeln!(s, "names {}", names.join("|"));
    // The logic's own state of every player: what each client's lines
    // must agree with for its own player.
    let mut truth = String::new();
    for (i, p) in ctx
        .players
        .players
        .iter()
        .enumerate()
        .take(ctx.players.player_count)
    {
        let selected = list.selections.current(i).map_or(0, |g| hash_ids(g.ids()));
        let _ = write!(
            truth,
            " p{i}={}:{}:{:x}:{}",
            p.money,
            p.skill_points,
            selected,
            String::from_utf16_lossy(&p.display_name)
        );
    }
    let _ = writeln!(s, "truth{truth}");
    let _ = writeln!(
        s,
        "money {} power {}/{} rank {} radar {} forced {}",
        shot.money, shot.power.0, shot.power.1, shot.rank_points, shot.has_radar, shot.radar_forced
    );
    let _ = writeln!(s, "sel {:x} {:?}", hash_ids(&shot.selected), shot.selected);
    match &shot.bar {
        Some(bar) => {
            let mut b = format!("bar {} {:?}", bar.object, bar.name);
            for button in &bar.buttons {
                let _ = write!(
                    b,
                    " [{}:{}:{}:{:?}]",
                    button.slot, button.label, button.enabled, button.availability
                );
            }
            for q in &bar.queue {
                let _ = write!(b, " q[{}:{:.0}]", q.label, q.percent * 100.0);
            }
            for g in &bar.group {
                let _ = write!(b, " g[{}x{}]", g.label, g.count);
            }
            if let Some(t) = &bar.ocl_timer {
                let _ = write!(b, " ocl[{}:{:.2}]", t.seconds, t.percent);
            }
            let cameos: Vec<bool> = bar
                .upgrade_cameos
                .iter()
                .flatten()
                .map(|&(_, has)| has)
                .collect();
            let _ = write!(b, " cameos {cameos:?}");
            let _ = writeln!(s, "{b}");
        }
        None => {
            let _ = writeln!(s, "bar none");
        }
    }
    let idle: Vec<String> = shot
        .idle_workers
        .iter()
        .map(|w| format!("{}>{}", w.id, w.select))
        .collect();
    let _ = writeln!(s, "idle {}", idle.join(" "));
    for row in &shot.superweapons {
        let _ = writeln!(
            s,
            "sw {}{} bold {} colour {:?}",
            row.name, row.time, row.bold, row.colour
        );
    }
    if let Some(view) = &shot.observer {
        let rows: Vec<String> = view
            .rows
            .iter()
            .map(|r| format!("{}:{}:{:?}", r.player, r.label, r.colour))
            .collect();
        let _ = writeln!(s, "obs {}", rows.join(" | "));
        for i in &view.info {
            let _ = writeln!(
                s,
                "obsinfo {} {} u{} b{} k{} l{} ${}",
                i.player, i.name, i.units, i.buildings, i.killed, i.lost, i.money
            );
        }
    }
    let defeated: Vec<String> = shot
        .defeated
        .iter()
        .map(|(i, n)| format!("{i}:{n}"))
        .collect();
    let _ = writeln!(s, "defeated {}", defeated.join(" "));
    for row in &shot.diplomacy {
        let _ = writeln!(
            s,
            "diplo {} / {} / {} / {} {:?}",
            row.name, row.side, row.team, row.status, row.colour
        );
    }
    if let Some(g) = &shot.generals {
        let _ = writeln!(
            s,
            "general rank {} points {} progress {} {}",
            g.rank, g.points, g.progress, g.title
        );
    }
    let _ = writeln!(s, "outcome {:?}", shot.outcome);
    // The drawn objects (a model's owner is an index into the list).
    let mut drawn: Vec<ObjectId> = shot
        .drawn
        .owners
        .iter()
        .map(|&i| list.objects[i].id)
        .collect();
    drawn.sort_unstable();
    drawn.dedup();
    let mut picks: Vec<ObjectId> = shot.objects.iter().map(|o| o.id).collect();
    picks.sort_unstable();
    let own = shot.objects.iter().filter(|o| o.own).count();
    let _ = writeln!(
        s,
        "drawn {} {:x} picks {} own {own} {:x} models {} ghosts {}",
        drawn.len(),
        hash_ids(&drawn),
        picks.len(),
        hash_ids(&picks),
        shot.drawn.owners.len(),
        shot.drawn.models.len() - shot.drawn.owners.len()
    );
    let _ = writeln!(
        s,
        "shroud {:x} radar {:x}",
        fnv(shot.drawn.shroud.levels.iter().copied()),
        fnv(shot.radar_shroud.alphas.iter().copied())
    );
    let radar: Vec<String> = shot
        .radar
        .iter()
        .map(|(e, p)| format!("{e:?}@{:.0},{:.0}", p[0], p[1]))
        .collect();
    let _ = writeln!(s, "radarev {}", radar.join(" "));
    let floating: Vec<String> = shot.floating.iter().map(|l| l.text.clone()).collect();
    let _ = writeln!(s, "floating {}", floating.join(" "));
    let _ = writeln!(
        s,
        "home {:?} hero {:?} lastradar {:?}",
        shot.home.map(|h| [h[0].round(), h[1].round()]),
        shot.hero.map(|h| h.0),
        shot.last_radar_event.map(|p| [p[0].round(), p[1].round()])
    );
}

/// `ui-dump`: plays `replay` headless as the player of `slot` (the
/// recording's local one by default) as the live client sees it (its
/// selection the logic's, as a click made it, not playback's), writing
/// the dump to `out`. A LAN client's `LastReplay.rep` played as its own
/// slot gives the lines that client's dump must have.
pub(crate) fn run(
    replay: &Path,
    slot: Option<usize>,
    out: &Path,
    every: u32,
) -> io::Result<String> {
    use oxide_hour_tools::headless::InstallPaths;
    let paths = InstallPaths::from_env()?;
    let mut fs = paths.open_file_system()?;
    let mut loaders = super::draw_checks::loaders(&mut fs);
    if let Some(info) = oxide_hour_formats::replay::parse_replay(&std::fs::read(replay)?)?
        .header
        .game_info
    {
        loaders.slots = info.slots.to_vec();
    }
    let mut dump = UiDump::create(out, every)?;
    // `run_logic`'s radar events, from the logic's state.
    let mut radar_watch = (
        crate::audio::eva::Watch::default(),
        crate::audio::eva::Eva::new(Default::default()),
        oxide_hour_data::audio::MiscAudio::default(),
    );
    let mut on_frame = |frame: &mut LiveFrame<'_, '_>| {
        let mut shot = super::snapshot(frame, &mut fs, &mut loaders, None, None, false);
        radar_watch.0.observe(
            frame.list,
            frame.ctx,
            frame.human,
            &mut radar_watch.1,
            &radar_watch.2,
        );
        shot.radar = radar_watch.0.take_radar_events();
        radar_watch.0.take_messages();
        shot.last_radar_event = radar_watch.0.last_radar_event();
        dump.frame(frame, &shot, &loaders)?;
        Ok(true)
    };
    let summary = super::run_replay_seat_as(&paths, replay, slot, &mut on_frame)?;
    Ok(format!(
        "ui-dump {}: {} frames{}",
        summary.map_name,
        summary.frames_run,
        summary
            .stop
            .as_ref()
            .map_or(String::new(), |(f, e)| format!("; stopped at {f}: {e}"))
    ))
}

#[cfg(test)]
mod tests {
    use super::super::draw_checks::loaders;
    use super::super::{run_replay_seat_as, snapshot};
    use oxide_hour_tools::headless::{InstallPaths, LiveFrame};

    /// The 2v2 corpus replay on Flooded Plains: two humans and two computers.
    const REPLAY: &str = "Replays/00-31-22_2v2_Derky_DESKTOPJ_HardAI_HardAI.rep";

    /// A game of slots seen live (the LAN client's path: the logic's
    /// selection, no playback): every player is named by its slot, the
    /// local human by its own name rather than the machine's, and each
    /// computer by its slot's difficulty, as every other client names them
    /// (`startNewGame`'s `playerDisplayName`).
    #[test]
    #[cfg_attr(debug_assertions, ignore = "the release suite plays the replay")]
    fn a_slotted_game_names_every_player_by_its_slot() {
        let (Ok(paths), Some(corpus)) = (
            InstallPaths::from_env(),
            oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_CORPUS"),
        ) else {
            eprintln!(
                "skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory and \
                 OXIDE_HOUR_REPLAY_CORPUS to the 1.04 replay corpus"
            );
            return;
        };
        let replay = std::path::Path::new(&corpus).join(REPLAY);
        let info =
            oxide_hour_formats::replay::parse_replay(&std::fs::read(&replay).expect("replay"))
                .expect("a replay")
                .header
                .game_info
                .expect("a multiplayer replay");
        // Each seat: the local human's, the other human's and a computer's.
        for slot in [0, 1, 2] {
            let mut fs = paths.open_file_system().expect("the game");
            let mut loaders = loaders(&mut fs);
            loaders.slots = info.slots.to_vec();
            let mut checked = false;
            let mut on_frame = |frame: &mut LiveFrame<'_, '_>| {
                snapshot(frame, &mut fs, &mut loaders, None, None, false);
                let names = loaders.names.as_deref().expect("the names");
                for (i, p) in frame
                    .ctx
                    .players
                    .players
                    .iter()
                    .enumerate()
                    .take(frame.ctx.players.player_count)
                {
                    assert_eq!(
                        names[i],
                        String::from_utf16_lossy(&p.display_name),
                        "seen from slot {slot}, player {i} is named by its slot"
                    );
                }
                checked = true;
                Ok(false)
            };
            run_replay_seat_as(&paths, &replay, Some(slot), &mut on_frame).expect("the replay");
            assert!(checked, "a frame was seen from slot {slot}");
        }
    }
}
