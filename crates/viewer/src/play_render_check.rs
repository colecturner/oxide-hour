//! Scripted play runs that check, each frame, the client against the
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
//!   civilian building, shows its ghost unseen). A ghost shows the models
//!   its drawable last drew (`snapShot` on the frame it fogs) and does not
//!   change while it stands.
//! - An object in `AIDeadState` is drawn in a `DYING` state (or a
//!   transition into one) by each draw module that has a matching one.
//!
//! In the first run the human's dozer drives to the computer's base,
//! looks, comes home (the base's structures fog into ghosts), goes back,
//! and the computer resigns in its sight, so its objects die and are
//! deleted while seen. In the second, two computer players fight on three
//! maps, checked from the first one's view.

use super::{owner, snapshot, Loaders, Snapshot, MSG_CREATE_SELECTED_GROUP, MSG_SELF_DESTRUCT};
use crate::controlbar::ImageLoader;
use crate::fog::{invisible_by_stealth, kind_bit};
use crate::models::{ModelInstance, ModelLibrary, StateRef};
use crate::watch3d::PlayScene;
use crate::{anim2d, generals, icons};
use iron_dunes_formats::game_info::{GameInfo, GameSlot, SlotState};
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_logic::art::condition_bit;
use iron_dunes_logic::command_list::{GameMessage, MSG_DO_MOVETO};
use iron_dunes_logic::object::{ObjectId, OBJECT_STATUS_DESTROYED};
use iron_dunes_logic::partition::CellShroudStatus;
use iron_dunes_logic::player::Relationship;
use iron_dunes_tools::headless::{
    run_skirmish, run_skirmish_game, InstallPaths, LiveFrame, ScenarioOptions, Seat, SkirmishGame,
    SkirmishOptions,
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

/// What a run covered, to make sure each check had something to check.
#[derive(Debug, Default, Clone, Copy)]
struct Coverage {
    enemy_drawn: u32,
    enemy_hidden: u32,
    enemy_picked: u32,
    enemy_on_radar: u32,
    ghosts: u32,
    enemy_ghosts: u32,
    /// Ghost snapshots compared with what their drawables last drew.
    ghost_snapshots: u32,
    dying: u32,
    deleted_after_drawn: u32,
}

impl Coverage {
    fn add(&mut self, o: &Coverage) {
        self.enemy_drawn += o.enemy_drawn;
        self.enemy_hidden += o.enemy_hidden;
        self.enemy_picked += o.enemy_picked;
        self.enemy_on_radar += o.enemy_on_radar;
        self.ghosts += o.ghosts;
        self.enemy_ghosts += o.enemy_ghosts;
        self.ghost_snapshots += o.ghost_snapshots;
        self.dying += o.dying;
        self.deleted_after_drawn += o.deleted_after_drawn;
    }
}

/// The logic's view of each object for the human, kept across frames.
#[derive(Default)]
struct Sight {
    /// Some cell clear while it lived.
    seen: HashSet<ObjectId>,
    immobile: HashSet<ObjectId>,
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

/// What a ghost or a drawable shows: each model and its house colour.
type ModelKeys = Vec<(u32, [u32; 3])>;

fn model_keys<'a>(models: impl Iterator<Item = &'a ModelInstance>) -> ModelKeys {
    let mut keys: ModelKeys = models
        .map(|m| (m.model, m.house.map(f32::to_bits)))
        .collect();
    keys.sort_unstable();
    keys
}

/// A ghost's snapshot as the checks saw it taken.
struct GhostSeen {
    keys: ModelKeys,
    /// Its object was the local player's enemy when it was taken.
    was_enemy: bool,
    /// Its drawable has been drawn since, so a new snapshot may replace it.
    redrawn: bool,
}

/// The checks, frame by frame, with what they carry across frames.
#[derive(Default)]
struct Checker {
    sight: Sight,
    cover: Coverage,
    drawn_before: HashSet<ObjectId>,
    /// The models each object drew on the last frame it was drawn.
    last_drawn: HashMap<ObjectId, ModelKeys>,
    /// Each standing ghost as its snapshot showed it.
    ghost_models: HashMap<ObjectId, GhostSeen>,
    failures: Vec<String>,
}

impl Checker {
    fn fail(&mut self, what: String) {
        if self.failures.len() < 20 {
            self.failures.push(what);
        }
    }

    /// Checks one frame's draw (`snap`, after the client stepped) against
    /// the logic.
    fn frame(&mut self, frame: &LiveFrame<'_, '_>, snap: &Snapshot, loaders: &Loaders) {
        let now = frame.ctx.frame;
        let dying = condition_bit("DYING");
        self.sight.update(frame);
        let (list, ctx) = (&*frame.list, &*frame.ctx);
        let human = ctx.players.players.get(frame.human);
        let enemy = |team: usize| {
            human.is_some_and(|p| p.get_relationship(ctx.teams, team) == Relationship::Enemies)
        };
        let registered: HashSet<usize> = list.registered.iter().copied().collect();
        // What the 3D view draws.
        let mut drawn = HashSet::new();
        let mut by_owner: HashMap<ObjectId, Vec<&ModelInstance>> = HashMap::new();
        for (i, &index) in snap.drawn.owners.iter().enumerate() {
            let o = &list.objects[index];
            by_owner
                .entry(o.id)
                .or_default()
                .push(&snap.drawn.models[i]);
            if !drawn.insert(o.id) {
                continue;
            }
            if !registered.contains(&index)
                || o.status & OBJECT_STATUS_DESTROYED != 0
                || o.contained_by.is_some()
            {
                self.fail(format!(
                    "frame {now}: deleted or contained {:?} drawn",
                    o.id
                ));
                continue;
            }
            if enemy(o.team) {
                self.cover.enemy_drawn += 1;
                if !self.sight.visible.contains(&o.id) {
                    self.fail(format!("frame {now}: enemy {:?} drawn in the fog", o.id));
                }
                if invisible_by_stealth(list, ctx, index, frame.human) {
                    self.fail(format!("frame {now}: stealthed enemy {:?} drawn", o.id));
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
                self.cover.enemy_hidden += 1;
            }
        }
        // Objects drawn on an earlier frame and since deleted.
        let mut deleted = 0;
        self.drawn_before.retain(|&id| {
            let alive = list
                .find(id)
                .is_some_and(|i| list.objects[i].status & OBJECT_STATUS_DESTROYED == 0);
            deleted += u32::from(!alive);
            alive
        });
        self.cover.deleted_after_drawn += deleted;
        self.drawn_before.extend(drawn.iter().copied());
        // What a click picks and the radar shows.
        for p in &snap.objects {
            if !p.enemy {
                continue;
            }
            self.cover.enemy_picked += 1;
            self.cover.enemy_on_radar += u32::from(p.on_radar);
            if !self.sight.visible.contains(&p.id) {
                self.fail(format!("frame {now}: fogged enemy {:?} pickable", p.id));
            }
        }
        // Each ghost's snapshot: what its drawable drew on the frame it
        // fogged (or last drew, if the fog hid it at once). It changes
        // only by a new snapshot, which needs the drawable to have been
        // drawn since the last (`snapShot` frees the old one; a ghost the
        // fog kept while the object was shrouded or clear can be replaced
        // that way). Whether its object was an enemy then is kept: a
        // neutral structure's ghost stands unseen, and stays when an enemy
        // captures the structure out of sight.
        let fog = loaders.scene.fog();
        self.ghost_models
            .retain(|id, _| fog.ghosts.contains_key(id));
        for (&id, ghost) in &fog.ghosts {
            let keys = model_keys(ghost.models.iter());
            if let Some(g) = self.ghost_models.get(&id) {
                if g.keys == keys {
                    continue;
                }
                if !g.redrawn {
                    self.fail(format!(
                        "frame {now}: ghost of {id:?} changed while it stood"
                    ));
                    continue;
                }
            }
            let last = by_owner
                .get(&id)
                .map(|m| model_keys(m.iter().copied()))
                .or_else(|| self.last_drawn.get(&id).cloned());
            if let Some(last) = last {
                self.cover.ghost_snapshots += 1;
                if last != keys {
                    self.fail(format!(
                        "frame {now}: ghost of {id:?} shows {keys:?}, its drawable last drew {last:?}"
                    ));
                }
            }
            let was_enemy = list.find(id).is_some_and(|i| enemy(list.objects[i].team));
            self.ghost_models.insert(
                id,
                GhostSeen {
                    keys,
                    was_enemy,
                    redrawn: false,
                },
            );
        }
        for id in by_owner.keys() {
            if let Some(g) = self.ghost_models.get_mut(id) {
                g.redrawn = true;
            }
        }
        // The ghosts drawn.
        for id in fog.drawn_ghost_ids() {
            self.cover.ghosts += 1;
            if !self.sight.immobile.contains(&id) {
                self.fail(format!("frame {now}: ghost of mobile {id:?}"));
            }
            if self.ghost_models.get(&id).is_some_and(|g| g.was_enemy) {
                self.cover.enemy_ghosts += 1;
                if !self.sight.seen.contains(&id) {
                    let name = list.find(id).map(|i| {
                        let o = &list.objects[i];
                        format!(
                            "{} owned by {}",
                            String::from_utf8_lossy(&ctx.things.templates[o.template].name),
                            owner(ctx, o)
                        )
                    });
                    self.fail(format!(
                        "frame {now}: ghost of unseen enemy {id:?} {name:?}"
                    ));
                }
            }
        }
        for (&id, models) in &by_owner {
            self.last_drawn
                .insert(id, model_keys(models.iter().copied()));
        }
        self.last_drawn
            .retain(|&id, _| list.find(id).is_some() || fog.ghosts.contains_key(&id));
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
                self.fail(format!("frame {now}: dying {:?} not animated", o.id));
                continue;
            };
            let condition = anim.condition().unwrap_or(0);
            if condition & dying == 0 {
                self.fail(format!("frame {now}: dying {:?} drawn alive", o.id));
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
                self.cover.dying += 1;
                let ok = match m.state {
                    Some(StateRef::Transition(_)) => true,
                    Some(StateRef::State(i)) => d.condition_states[i]
                        .conditions_yes
                        .iter()
                        .any(|&c| c & dying != 0),
                    _ => false,
                };
                if !ok {
                    self.fail(format!(
                        "frame {now}: dying {:?} {} module {module} in {:?} (condition {condition:#x})",
                        o.id,
                        String::from_utf8_lossy(&ctx.things.templates[o.template].name),
                        m.state
                    ));
                }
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
        idle_workers: Vec::new(),
        superweapons: crate::superweapons::Superweapons::new(),
        superweapon_eva: Vec::new(),
        radius_cursors: crate::radius_cursor::load(fs),
        radius_textures: HashMap::new(),
        floating: None,
        floating_frame: None,
        selection_flash: (0.5, false),
        flashes: HashMap::new(),
        was_selected: HashSet::new(),
        campaign: false,
        radar_shroud: Default::default(),
        radar_overlay: None,
        slots: Vec::new(),
        building: Default::default(),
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
