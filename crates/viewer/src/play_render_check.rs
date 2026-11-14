//! A scripted play run that checks, each frame, the client against the
//! logic it draws:
//!
//! - No enemy is drawn, picked or on the radar unless one of its cells is
//!   clear for the local player (or it is `ALWAYS_VISIBLE`, outside the
//!   partition, or the partition has not run yet), allowing the
//!   `m_shroudClearFrame` grace after it was last wholly clear, and none
//!   while its stealth hides it.
//! - Every drawn object is registered and not destroyed: nothing is drawn
//!   after the logic deletes it.
//! - Ghost objects are drawn only for immobile objects, and an enemy's
//!   only once the player saw it (a neutral structure, such as a map's
//!   civilian building, shows its ghost unseen).
//! - An object in `AIDeadState` is drawn in a `DYING` state (or a
//!   transition into one) by each draw module that has a matching one.
//!
//! The human's dozer drives to the computer's base, looks, comes home
//! (the base's structures fog into ghosts), goes back, and the computer
//! resigns in its sight, so its objects die and are deleted while seen.

use super::{owner, snapshot, Loaders, MSG_CREATE_SELECTED_GROUP, MSG_SELF_DESTRUCT};
use crate::controlbar::ImageLoader;
use crate::fog::{invisible_by_stealth, kind_bit};
use crate::models::{ModelLibrary, StateRef};
use crate::watch3d::PlayScene;
use crate::{anim2d, generals, icons};
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_logic::art::condition_bit;
use iron_dunes_logic::command_list::{GameMessage, MSG_DO_MOVETO};
use iron_dunes_logic::object::{ObjectId, OBJECT_STATUS_DESTROYED};
use iron_dunes_logic::partition::CellShroudStatus;
use iron_dunes_logic::player::Relationship;
use iron_dunes_tools::headless::{
    run_skirmish, InstallPaths, LiveFrame, ScenarioOptions, Seat, SkirmishOptions,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// `LOGICFRAMES_PER_SECOND`.
const SECOND: u32 = 30;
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

/// What the run covered, to make sure each check had something to check.
#[derive(Debug, Default)]
struct Coverage {
    enemy_drawn: u32,
    enemy_hidden: u32,
    enemy_picked: u32,
    enemy_on_radar: u32,
    ghosts: u32,
    enemy_ghosts: u32,
    dying: u32,
    deleted_after_drawn: u32,
}

/// The logic's view of each object for the human, kept across frames.
#[derive(Default)]
struct Sight {
    /// Some cell clear while it lived.
    seen: HashSet<ObjectId>,
    immobile: HashSet<ObjectId>,
    /// The human's enemies.
    enemies: HashSet<ObjectId>,
    /// The last frame all its cells were clear.
    clear: HashMap<ObjectId, u32>,
    /// Visible this frame.
    visible: HashSet<ObjectId>,
}

impl Sight {
    fn update(&mut self, frame: &LiveFrame<'_, '_>) {
        let (list, ctx, human) = (&*frame.list, &*frame.ctx, frame.human);
        let now = ctx.frame;
        let always = kind_bit("ALWAYS_VISIBLE");
        let immobile = kind_bit("IMMOBILE");
        let pm = &list.partition;
        self.visible.clear();
        for &index in &list.registered {
            let o = &list.objects[index];
            if o.status & OBJECT_STATUS_DESTROYED != 0 || o.contained_by.is_some() {
                continue;
            }
            let kind = ctx.things.templates[o.template].kind_of;
            if kind & immobile != 0 {
                self.immobile.insert(o.id);
            }
            let enemy =
                ctx.players.players.get(human).is_some_and(|p| {
                    p.get_relationship(ctx.teams, o.team) == Relationship::Enemies
                });
            if enemy {
                self.enemies.insert(o.id);
            }
            let data = pm.data.get(index).and_then(Option::as_ref);
            let (visible, all_clear) = match data {
                _ if kind & always != 0 => (true, false),
                None => (true, false),
                _ if !pm.updated_since_last_reset => (true, false),
                Some(d) => {
                    let clear = d
                        .cells
                        .iter()
                        .filter(|&&c| pm.cells[c].shroud_status(human) == CellShroudStatus::Clear)
                        .count();
                    (clear > 0, clear > 0 && clear == d.cells.len())
                }
            };
            if all_clear {
                self.clear.insert(o.id, now);
            }
            let grace = self
                .clear
                .get(&o.id)
                .filter(|&&f| f != 0)
                .is_some_and(|&f| {
                    let limit = if o.effectively_dead { 5 } else { 2 } * SECOND;
                    now < f + limit
                });
            if visible && data.is_some() {
                self.seen.insert(o.id);
            }
            if visible || grace {
                self.visible.insert(o.id);
            }
        }
    }
}

fn loaders(fs: &mut FileSystem) -> Loaders {
    let mut library = ModelLibrary::new();
    let scene = PlayScene::new(fs, &mut library);
    let mut images = ImageLoader::new(fs);
    let anims = Arc::new(anim2d::Library::new(images.animations(fs)));
    Loaders {
        library,
        images,
        anims,
        difficulty: 2,
        names: None,
        score_screen: None,
        scene,
        text: generals::Text::load(fs),
        end_screens: HashMap::new(),
        ammo_place: icons::AmmoPipPlace::load(fs),
        power_bar: None,
        chrome: None,
        replay_selection: None,
        selection_flash: (0.5, false),
        flashes: HashMap::new(),
        was_selected: HashSet::new(),
        campaign: false,
        radar_shroud: Default::default(),
        radar_overlay: None,
    }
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
    let dying = condition_bit("DYING");
    let mut sight = Sight::default();
    let mut cover = Coverage::default();
    let mut phase = Phase::Out;
    let mut drawn_before: HashSet<ObjectId> = HashSet::new();
    let mut failures: Vec<String> = Vec::new();
    let fail = |failures: &mut Vec<String>, what: String| {
        if failures.len() < 20 {
            failures.push(what);
        }
    };
    run_skirmish(&paths, &options, |frame| {
        let now = frame.ctx.frame;
        sight.update(frame);
        let snap = snapshot(frame, &mut fs, &mut loaders, None, false);
        let (list, ctx) = (&*frame.list, &*frame.ctx);
        let human = ctx.players.players.get(frame.human);
        let enemy = |team: usize| {
            human.is_some_and(|p| p.get_relationship(ctx.teams, team) == Relationship::Enemies)
        };
        let registered: HashSet<usize> = list.registered.iter().copied().collect();
        // What the 3D view draws.
        let mut drawn = HashSet::new();
        for &index in &snap.drawn.owners {
            let o = &list.objects[index];
            if !drawn.insert(o.id) {
                continue;
            }
            if !registered.contains(&index)
                || o.status & OBJECT_STATUS_DESTROYED != 0
                || o.contained_by.is_some()
            {
                fail(
                    &mut failures,
                    format!("frame {now}: deleted or contained {:?} drawn", o.id),
                );
                continue;
            }
            if enemy(o.team) {
                cover.enemy_drawn += 1;
                if !sight.visible.contains(&o.id) {
                    fail(
                        &mut failures,
                        format!("frame {now}: enemy {:?} drawn in the fog", o.id),
                    );
                }
                if invisible_by_stealth(list, ctx, index, frame.human) {
                    fail(
                        &mut failures,
                        format!("frame {now}: stealthed enemy {:?} drawn", o.id),
                    );
                }
            }
        }
        for &index in &list.registered {
            let o = &list.objects[index];
            if o.status & OBJECT_STATUS_DESTROYED == 0
                && o.contained_by.is_none()
                && enemy(o.team)
                && !drawn.contains(&o.id)
            {
                cover.enemy_hidden += 1;
            }
        }
        // Objects drawn on an earlier frame and since deleted.
        drawn_before.retain(|&id| {
            let alive = list
                .find(id)
                .is_some_and(|i| list.objects[i].status & OBJECT_STATUS_DESTROYED == 0);
            if !alive {
                cover.deleted_after_drawn += 1;
            }
            alive
        });
        drawn_before.extend(drawn.iter().copied());
        // What a click picks and the radar shows.
        for p in &snap.objects {
            if !p.enemy {
                continue;
            }
            cover.enemy_picked += 1;
            cover.enemy_on_radar += u32::from(p.on_radar);
            if !sight.visible.contains(&p.id) {
                fail(
                    &mut failures,
                    format!("frame {now}: fogged enemy {:?} pickable", p.id),
                );
            }
        }
        // The ghosts.
        for id in loaders.scene.fog().drawn_ghost_ids() {
            cover.ghosts += 1;
            if !sight.immobile.contains(&id) {
                fail(
                    &mut failures,
                    format!("frame {now}: ghost of mobile {id:?}"),
                );
            }
            if sight.enemies.contains(&id) {
                cover.enemy_ghosts += 1;
                if !sight.seen.contains(&id) {
                    fail(
                        &mut failures,
                        format!("frame {now}: ghost of unseen enemy {id:?}"),
                    );
                }
            }
        }
        // The dying.
        for &index in &list.registered {
            let o = &list.objects[index];
            if o.status & OBJECT_STATUS_DESTROYED != 0 || o.contained_by.is_some() {
                continue;
            }
            if crate::animate::death_conditions(list, index) & dying == 0 {
                continue;
            }
            let Some(anim) = loaders.scene.animator().object(o.id) else {
                fail(
                    &mut failures,
                    format!("frame {now}: dying {:?} not animated", o.id),
                );
                continue;
            };
            let condition = anim.condition().unwrap_or(0);
            if condition & dying == 0 {
                fail(
                    &mut failures,
                    format!("frame {now}: dying {:?} drawn alive", o.id),
                );
                continue;
            }
            for (module, m) in anim.modules.iter().enumerate() {
                let Some(d) = loaders.library.module_data(o.template, module) else {
                    continue;
                };
                let bits = condition & !d.ignore_condition_states;
                let has_dying = d.condition_states.iter().any(|s| {
                    s.conditions_yes
                        .iter()
                        .any(|&c| c & dying != 0 && c & !bits == 0)
                });
                if !has_dying {
                    continue;
                }
                cover.dying += 1;
                let ok = match m.state {
                    Some(StateRef::Transition(_)) => true,
                    Some(StateRef::State(i)) => d.condition_states[i]
                        .conditions_yes
                        .iter()
                        .any(|&c| c & dying != 0),
                    _ => false,
                };
                if !ok {
                    fail(
                        &mut failures,
                        format!(
                            "frame {now}: dying {:?} module {module} in {:?}",
                            o.id, m.state
                        ),
                    );
                }
            }
        }
        // The script.
        let (units, theirs, ours) = units_and_bases(frame);
        let base_seen = list.registered.iter().any(|&i| {
            let o = &list.objects[i];
            owner(ctx, o) == frame.computer
                && ctx.things.templates[o.template].kind_of & kind_bit("COMMANDCENTER") != 0
                && sight.visible.contains(&o.id)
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
            Phase::Home(since) if cover.enemy_ghosts > 0 && now > since + 10 * SECOND => {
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
        Ok(!done && now < LAST_FRAME && failures.is_empty())
    })
    .expect("the skirmish");
    eprintln!("render check: {phase:?} {cover:?}");
    assert!(failures.is_empty(), "{failures:#?}");
    assert!(
        matches!(phase, Phase::Resigned(_)),
        "the script stalled: {phase:?}"
    );
    let c = &cover;
    assert!(
        c.enemy_drawn > 0
            && c.enemy_hidden > 0
            && c.enemy_picked > 0
            && c.enemy_on_radar > 0
            && c.enemy_ghosts > 0
            && c.dying > 0
            && c.deleted_after_drawn > 0,
        "a check had nothing to check: {c:?}"
    );
}
