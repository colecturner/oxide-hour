//! Scripted play runs that hold the client to the render-vs-logic checks
//! of [`super::draw_checks`] each frame.
//!
//! In the first run the human's dozer drives to the computer's base,
//! looks, comes home (the base's structures fog into ghosts), goes back,
//! and the computer resigns in its sight, so its objects die and are
//! deleted while seen. In the second, two computer players fight on three
//! maps, checked from the first one's view.

use super::draw_checks::{loaders, Checker, Coverage, SECOND};
use super::{owner, snapshot, MSG_CREATE_SELECTED_GROUP, MSG_SELF_DESTRUCT};
use crate::fog::kind_bit;
use iron_dunes_formats::game_info::{GameInfo, GameSlot, SlotState};
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_logic::command_list::{GameMessage, MSG_DO_MOVETO};
use iron_dunes_logic::object::{ObjectId, OBJECT_STATUS_DESTROYED};
use iron_dunes_tools::headless::{
    run_skirmish, run_skirmish_game, InstallPaths, LiveFrame, ScenarioOptions, Seat, SkirmishGame,
    SkirmishOptions,
};

/// The run stops here whatever happened.
const LAST_FRAME: u32 = 12_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Driving to the computer's base.
    Out,
    /// Its command center seen since this frame.
    Looking(u32),
    /// Driving home since this frame.
    Home(u32),
    /// Driving back for the resignation.
    Again,
    /// The computer resigned on this frame.
    Resigned(u32),
}

/// The human's mobile units, and where the computer's and the human's
/// command centers stand.
fn units_and_bases(
    frame: &LiveFrame<'_, '_>,
) -> (Vec<ObjectId>, Option<[f32; 3]>, Option<[f32; 3]>) {
    let (list, ctx) = (&*frame.list, &*frame.ctx);
    let (structure, cc) = (kind_bit("STRUCTURE"), kind_bit("COMMANDCENTER"));
    let mut units = Vec::new();
    let (mut theirs, mut ours) = (None, None);
    for &index in &list.registered {
        let o = &list.objects[index];
        if o.status & OBJECT_STATUS_DESTROYED != 0 || o.effectively_dead {
            continue;
        }
        let kind = ctx.things.templates[o.template].kind_of;
        let who = owner(ctx, o);
        let at = o.position;
        if kind & cc != 0 && who == frame.computer {
            theirs = Some(at);
        } else if kind & cc != 0 && who == frame.human {
            ours = Some(at);
        } else if who == frame.human && kind & structure == 0 && o.contained_by.is_none() {
            units.push(o.id);
        }
    }
    (units, theirs, ours)
}

fn move_to(frame: &mut LiveFrame<'_, '_>, units: &[ObjectId], to: [f32; 3]) {
    let mut select = GameMessage::new(MSG_CREATE_SELECTED_GROUP, frame.human as i32);
    select.append_boolean_argument(true);
    for &id in units {
        select.append_object_id_argument(id);
    }
    frame.commands.append(select);
    let mut go = GameMessage::new(MSG_DO_MOVETO, frame.human as i32);
    go.append_location_argument(to);
    frame.commands.append(go);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "the release suite plays the scripted run")]
fn play_draws_picks_and_maps_only_what_the_logic_lets_the_player_see() {
    let Ok(paths) = InstallPaths::from_env() else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let mut fs = FileSystem::open(&paths.game, paths.base.as_deref()).expect("the game");
    let mut loaders = loaders(&mut fs);
    let options = SkirmishOptions {
        scenario: ScenarioOptions {
            seed: 7,
            ..ScenarioOptions::default()
        },
        human: Seat {
            faction: "FactionAmerica".into(),
            difficulty: None,
        },
        computer: Seat {
            faction: "FactionAmerica".into(),
            difficulty: Some(2),
        },
    };
    let mut check = Checker::default();
    let mut phase = Phase::Out;
    run_skirmish(&paths, &options, |frame| {
        let now = frame.ctx.frame;
        let snap = snapshot(frame, &mut fs, &mut loaders, None, None, false);
        check.frame(frame, &snap, &loaders);
        // The script.
        let (list, ctx) = (&*frame.list, &*frame.ctx);
        let (units, theirs, ours) = units_and_bases(frame);
        let base_seen = list.registered.iter().any(|&i| {
            let o = &list.objects[i];
            owner(ctx, o) == frame.computer
                && ctx.things.templates[o.template].kind_of & kind_bit("COMMANDCENTER") != 0
                && check.sight.visible.contains(&o.id)
        });
        let next = match phase {
            Phase::Out | Phase::Again if now % (10 * SECOND) == 1 => {
                if let Some(to) = theirs {
                    move_to(frame, &units, to);
                }
                phase
            }
            Phase::Out if base_seen => Phase::Looking(now),
            Phase::Looking(since) if now > since + 5 * SECOND => {
                if let Some(to) = ours {
                    move_to(frame, &units, to);
                }
                Phase::Home(now)
            }
            Phase::Home(since) if check.cover.enemy_ghosts > 0 && now > since + 10 * SECOND => {
                if let Some(to) = theirs {
                    move_to(frame, &units, to);
                }
                Phase::Again
            }
            Phase::Again if base_seen => {
                let mut m = GameMessage::new(MSG_SELF_DESTRUCT, frame.computer as i32);
                m.append_boolean_argument(false);
                frame.commands.append(m);
                Phase::Resigned(now)
            }
            _ => phase,
        };
        phase = next;
        let done = matches!(phase, Phase::Resigned(at) if now > at + 15 * SECOND);
        Ok(!done && now < LAST_FRAME && check.failures.is_empty())
    })
    .expect("the skirmish");
    eprintln!("render check: {phase:?} {:?}", check.cover);
    assert!(check.failures.is_empty(), "{:#?}", check.failures);
    assert!(
        matches!(phase, Phase::Resigned(_)),
        "the script stalled: {phase:?}"
    );
    let c = &check.cover;
    assert!(
        c.enemy_drawn > 0
            && c.enemy_hidden > 0
            && c.enemy_picked > 0
            && c.enemy_on_radar > 0
            && c.enemy_ghosts > 0
            && c.ghost_snapshots > 0
            && c.dying > 0
            && c.deleted_after_drawn > 0,
        "a check had nothing to check: {c:?}"
    );
}

/// The maps of the computer-against-computer runs: a two-player desert
/// map, a six-player one and a snow map.
const AI_MAPS: [&[u8]; 3] = [
    b"maps\\tournament island\\tournament island.map",
    b"maps\\defcon6\\defcon6.map",
    b"maps\\winter wolf\\winter wolf.map",
];
/// Each computer-against-computer run's frames.
const AI_FRAMES: u32 = 9_000;

/// Two hard computer players fight; slot 0's player is the local one,
/// whose view the client draws and the checks hold to.
#[test]
#[cfg_attr(debug_assertions, ignore = "the release suite plays the scripted runs")]
fn two_computer_players_are_drawn_only_as_the_first_one_sees_them() {
    let Ok(paths) = InstallPaths::from_env() else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let mut fs = FileSystem::open(&paths.game, paths.base.as_deref()).expect("the game");
    let mut total = Coverage::default();
    let mut failures = Vec::new();
    for (n, map) in AI_MAPS.into_iter().enumerate() {
        let mut game_info = GameInfo {
            map: map.to_vec(),
            seed: 1000 + n as i32,
            starting_cash: 10_000,
            ..GameInfo::default()
        };
        for slot in 0..2 {
            game_info.slots[slot] = GameSlot {
                state: SlotState::BrutalAi,
                name: format!("Slot {slot}").encode_utf16().collect(),
                ..GameSlot::default()
            };
        }
        let game = SkirmishGame {
            game_info,
            local_slot: 0,
        };
        let mut loaders = loaders(&mut fs);
        let mut check = Checker::default();
        let mut last = 0;
        let summary = run_skirmish_game(&paths, &game, |frame| {
            last = frame.ctx.frame;
            let snap = snapshot(frame, &mut fs, &mut loaders, None, None, false);
            check.frame(frame, &snap, &loaders);
            Ok(frame.ctx.frame < AI_FRAMES && check.failures.is_empty())
        })
        .expect("the skirmish");
        let name = String::from_utf8_lossy(map);
        eprintln!("render check {name}: to frame {last} {:?}", check.cover);
        assert!(summary.stop.is_none(), "{name}: {:?}", summary.stop);
        failures.extend(check.failures.iter().map(|f| format!("{name}: {f}")));
        total.add(&check.cover);
    }
    assert!(failures.is_empty(), "{failures:#?}");
    let c = &total;
    assert!(
        c.enemy_drawn > 0
            && c.enemy_hidden > 0
            && c.enemy_ghosts > 0
            && c.ghost_snapshots > 0
            && c.dying > 0
            && c.deleted_after_drawn > 0,
        "a check had nothing to check: {c:?}"
    );
}

/// A computer's bomb truck disguises itself as the human's dozer beside
/// the human's command center; the human sees the dozer's draw modules in
/// the human's own colour (`changeVisualDisguise`).
#[test]
#[cfg_attr(debug_assertions, ignore = "the release suite plays the scripted run")]
fn an_enemys_disguised_bomb_truck_is_drawn_as_its_disguise_in_its_colour() {
    use iron_dunes_logic::object::{new_object, set_position};
    let Ok(paths) = InstallPaths::from_env() else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let mut fs = FileSystem::open(&paths.game, paths.base.as_deref()).expect("the game");
    let mut loaders = loaders(&mut fs);
    let options = SkirmishOptions {
        scenario: ScenarioOptions {
            seed: 11,
            ..ScenarioOptions::default()
        },
        human: Seat {
            faction: "FactionAmerica".into(),
            difficulty: None,
        },
        computer: Seat {
            faction: "FactionGLA".into(),
            difficulty: Some(0),
        },
    };
    let mut check = Checker::default();
    let mut truck = None;
    run_skirmish(&paths, &options, |frame| {
        let now = frame.ctx.frame;
        let snap = snapshot(frame, &mut fs, &mut loaders, None, None, false);
        check.frame(frame, &snap, &loaders);
        if now == SECOND {
            let (list, ctx) = (&mut *frame.list, &mut *frame.ctx);
            let dozer = list.registered.iter().copied().find(|&i| {
                let o = &list.objects[i];
                owner(ctx, o) == frame.human
                    && ctx.things.templates[o.template].kind_of & kind_bit("DOZER") != 0
            });
            let dozer = dozer.expect("the human's dozer");
            let at = list.objects[dozer].position;
            let template = ctx
                .things
                .find_index(b"GLAVehicleBombTruck")
                .expect("a bomb truck");
            let team = ctx.players.players[frame.computer].default_team;
            let t = new_object(list, ctx, template, team, 0).expect("the truck");
            set_position(list, ctx, t, [at[0] + 30.0, at[1] + 30.0, at[2]]).expect("placed");
            iron_dunes_logic::stealth::disguise_as_object(list, ctx, t, Some(dozer))
                .expect("disguised");
            truck = Some(list.objects[t].id);
        }
        Ok(now < 8 * SECOND && check.failures.is_empty())
    })
    .expect("the skirmish");
    eprintln!("render check: {:?}", check.cover);
    assert!(truck.is_some(), "the truck was made");
    assert!(check.failures.is_empty(), "{:#?}", check.failures);
    assert!(
        check.cover.disguised_drawn > 0,
        "the disguise was never drawn: {:?}",
        check.cover
    );
}

/// An Overlord's Gattling cannon rides on top of it: its container's
/// draw (`W3DOverlordTankDraw`) clears its `W3DDependencyModelDraw`,
/// which then draws at the Overlord's drawn `FIREPOINT01`
/// (`AttachToBoneInContainer`), turret and all. Riders a container
/// shows were never drawn before.
#[test]
#[cfg_attr(debug_assertions, ignore = "the release suite plays the scripted run")]
fn an_overlords_gattling_cannon_is_drawn_on_its_fire_point() {
    use iron_dunes_logic::object::{new_object, set_position};
    let Ok(paths) = InstallPaths::from_env() else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let mut fs = FileSystem::open(&paths.game, paths.base.as_deref()).expect("the game");
    let mut loaders = loaders(&mut fs);
    let options = SkirmishOptions {
        scenario: ScenarioOptions {
            seed: 12,
            ..ScenarioOptions::default()
        },
        human: Seat {
            faction: "FactionChina".into(),
            difficulty: None,
        },
        computer: Seat {
            faction: "FactionAmerica".into(),
            difficulty: Some(0),
        },
    };
    let mut check = Checker::default();
    let mut pair = None;
    let mut checked = 0;
    run_skirmish(&paths, &options, |frame| {
        let now = frame.ctx.frame;
        let snap = snapshot(frame, &mut fs, &mut loaders, None, None, false);
        check.frame(frame, &snap, &loaders);
        if let Some((overlord, gattling)) = pair {
            let list = &*frame.list;
            let (Some(o), Some(g)) = (list.find(overlord), list.find(gattling)) else {
                panic!("the Overlord or its cannon is gone");
            };
            let drawn = &snap.drawn;
            let library = &loaders.library;
            let fire_point = drawn
                .models
                .iter()
                .zip(&drawn.owners)
                .filter(|(_, &owner)| owner == o)
                .find_map(|(m, _)| {
                    library
                        .skeleton(m.model)
                        .bone(b"FIREPOINT01")
                        .map(|b| drawn.palette[m.bone_base as usize + b])
                })
                .expect("the Overlord's FIREPOINT01 is drawn");
            let (cannon, _) = drawn
                .models
                .iter()
                .zip(&drawn.owners)
                .find(|(_, &owner)| owner == g)
                .expect("the cannon is drawn");
            let root = drawn.palette[cannon.bone_base as usize];
            for (a, b) in fire_point.iter().zip(&root) {
                for (x, y) in a.iter().zip(b) {
                    assert!((x - y).abs() < 1e-3, "{fire_point:?} {root:?}");
                }
            }
            checked += 1;
        }
        if now == SECOND {
            let (list, ctx) = (&mut *frame.list, &mut *frame.ctx);
            let cc = list.registered.iter().copied().find(|&i| {
                let o = &list.objects[i];
                owner(ctx, o) == frame.human
                    && ctx.things.templates[o.template].kind_of & kind_bit("COMMANDCENTER") != 0
            });
            let at = list.objects[cc.expect("the human's command center")].position;
            let team = ctx.players.players[frame.human].default_team;
            let tank = ctx
                .things
                .find_index(b"ChinaTankOverlord")
                .expect("an Overlord");
            let overlord = new_object(list, ctx, tank, team, 0).expect("the Overlord");
            set_position(list, ctx, overlord, [at[0] + 80.0, at[1] + 80.0, at[2]]).expect("placed");
            let cannon = ctx
                .things
                .find_index(b"ChinaTankOverlordGattlingCannon")
                .expect("a Gattling cannon");
            let gattling = new_object(list, ctx, cannon, team, 0).expect("the cannon");
            iron_dunes_logic::contain::add_to_transport(list, ctx, overlord, gattling)
                .expect("contained");
            assert_eq!(list.objects[gattling].contained_by, Some(overlord));
            pair = Some((list.objects[overlord].id, list.objects[gattling].id));
        }
        Ok(now < 6 * SECOND && check.failures.is_empty())
    })
    .expect("the skirmish");
    eprintln!("render check: {:?}", check.cover);
    assert!(check.failures.is_empty(), "{:#?}", check.failures);
    assert!(checked > 0, "the cannon was never checked");
    assert!(check.cover.riders_drawn > 0, "{:?}", check.cover);
}
