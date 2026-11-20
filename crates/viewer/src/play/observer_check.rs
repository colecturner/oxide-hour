//! A corpus replay seen as retail plays one back, by `ReplayObserver`:
//! the observer's bar lists the playing players, the radar is forced on,
//! no command context shows, and the community player observer's view of
//! one player is that player's shroud, not the observer's revealed map.

use super::draw_checks::loaders;
use super::{replay_observer, snapshot};
use oxide_hour_logic::command_list::GameMessage;
use oxide_hour_logic::dispatch::selection::MSG_CREATE_SELECTED_GROUP;
use oxide_hour_tools::headless::{InstallPaths, LiveFrame};

/// The 2v2 corpus replay on Flooded Plains: four players and no observer.
const REPLAY: &str = "Replays/00-31-22_2v2_Derky_DESKTOPJ_HardAI_HardAI.rep";
/// The frame the player observer's view is checked.
const LOOK: u32 = 300;
/// The frame the observer selects a unit.
const PICK: u32 = 250;

#[test]
#[cfg_attr(debug_assertions, ignore = "the release suite plays the replay")]
fn a_replay_observer_lists_the_players_and_can_see_as_one() {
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
    let mut fs = paths.open_file_system().expect("the game");
    let mut loaders = loaders(&mut fs);
    loaders.replay_selection = Some(None);
    let info = oxide_hour_formats::replay::parse_replay(&std::fs::read(&replay).expect("replay"))
        .expect("a replay")
        .header
        .game_info
        .expect("a multiplayer replay");
    loaders.slots = info.slots.to_vec();
    let mut checked = 0;
    let mut looked = false;
    let mut on_frame = |frame: &mut LiveFrame<'_, '_>| {
        let observer = replay_observer(frame.ctx).expect("ReplayObserver");
        frame.human = observer;
        let snap = snapshot(frame, &mut fs, &mut loaders, None, None, false);
        let view = snap.observer.as_ref().expect("the observer's bar");
        assert_eq!(view.rows.len(), 4, "every playing player has a button");
        assert!(snap.radar_forced, "an observer's radar is forced on");
        assert!(
            snap.bar.is_none(),
            "the observer's bar has no command context"
        );
        assert!(
            view.rows
                .iter()
                .all(|r| r.image.is_some() && !r.label.is_empty()),
            "each button has its side's image and a label"
        );
        assert_eq!(view.info.len(), 4, "each player's counts");
        checked += 1;
        if frame.ctx.frame == PICK {
            // The observer clicks a player's unit, as the window's
            // `select` sends it.
            let player = view.rows[0].player;
            let unit = frame
                .list
                .objects
                .iter()
                .find(|o| {
                    super::owner(frame.ctx, o) == player
                        && !frame.ctx.things.templates[o.template]
                            .select_portrait
                            .is_empty()
                })
                .expect("a unit with a portrait")
                .id;
            let mut m = GameMessage::new(MSG_CREATE_SELECTED_GROUP, observer as i32);
            m.append_boolean_argument(true);
            m.append_object_id_argument(unit);
            frame.commands.append(m);
        }
        if frame.ctx.frame == LOOK {
            // `setPortraitByObject` for the observer's selection.
            let portrait = snap.observer_portrait.as_ref();
            assert!(
                portrait.is_some_and(|p| p.image.is_some()),
                "the observer's selection shows its portrait"
            );
        } else if frame.ctx.frame < PICK {
            assert!(snap.observer_portrait.is_none(), "nothing is selected");
        }
        if frame.ctx.frame == LOOK {
            // The revealed map against the first player's own view.
            let player = view.rows[0].player;
            let revealed = snap.radar_shroud.alphas.clone();
            loaders.local_player = Some(observer);
            frame.human = player;
            let theirs = snapshot(frame, &mut fs, &mut loaders, None, None, false);
            frame.human = observer;
            loaders.local_player = None;
            assert!(
                theirs.observer.is_some(),
                "the bar stays the observer's while viewing a player"
            );
            let hidden = |a: &[u8]| a.iter().filter(|&&v| v > 0).count();
            assert!(
                hidden(&theirs.radar_shroud.alphas) > hidden(&revealed),
                "the player's view keeps their shroud ({} cells against the observer's {})",
                hidden(&theirs.radar_shroud.alphas),
                hidden(&revealed),
            );
            looked = true;
        }
        Ok(frame.ctx.frame < LOOK)
    };
    super::run_replay_seat_as(&paths, &replay, None, &mut on_frame).expect("the replay");
    assert!(looked && checked > 0, "the replay reached frame {LOOK}");
}
