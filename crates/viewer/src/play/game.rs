//! `play --game-test <frames>`: a whole scripted skirmish through the
//! window, for auditing what a person playing would see. The script only
//! does what the mouse and keys do (radar clicks, clicks on units and
//! buttons, placement, the attack-move key) and reads only what the
//! window shows (the snapshot). It follows a build order (power, barracks,
//! supply, factory), keeps the factories training, sends attack-move waves
//! at the enemy and saves screenshots of fights and of the first laser.
//! It ends with the game's result or at the frame limit, and reports what
//! went wrong on the way (a click that did not select, a site never
//! found, slow frames).

use super::{flat, lock, suffixed, App, PickObject};
use crate::controlbar::Action;
use crate::radar;
use oxide_hour_logic::object::ObjectId;
use std::collections::HashMap;
use std::time::Instant;

/// Frames between two actions of the script, about a quick player's pace.
const ACTION_GAP: u32 = 8;
/// Frames between two fight screenshots.
const SHOT_GAP: u32 = 600;
const MAX_SHOTS: u32 = 6;
/// Frames between two attack waves.
const WAVE_GAP: u32 = 900;
const WAVE_SIZE: usize = 5;

/// The build order: a name and the button labels that mean it.
const ORDER: [(&str, &[&str]); 4] = [
    ("power", &["POWERPLANT", "REACTOR"]),
    ("barracks", &["BARRACKS"]),
    ("supply", &["SUPPLYCENTER", "SUPPLYSTASH"]),
    ("factory", &["WARFACTORY", "ARMSDEALER"]),
];
/// Units the script does not train for the army.
const NOT_ARMY: [&str; 8] = [
    "DOZER",
    "WORKER",
    "CHINOOK",
    "SUPPLY",
    "AMBULANCE",
    "TROOPCRAWLER",
    "PILOT",
    "HACKER",
];

fn squash(label: &str) -> String {
    label
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_uppercase()
}

/// A structure in sight at under half health.
fn latest_damaged(own: &[PickObject], enemies: &[PickObject]) -> Option<[f32; 2]> {
    own.iter()
        .chain(enemies)
        .find(|o| o.structure && o.on_radar && !o.under_construction && o.health < 0.5)
        .map(|o| [o.position[0], o.position[1]])
}

/// The process's resident memory in megabytes (0 where `/proc` has none).
fn resident_mb() -> u64 {
    std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| s.split_whitespace().nth(1)?.parse::<u64>().ok())
        .map_or(0, |pages| pages * 4096 / (1 << 20))
}

/// The last picture's path; an empty one draws without saving.
fn end_shot(screenshot: Option<&std::path::Path>) -> std::path::PathBuf {
    screenshot.map(|p| suffixed(p, "end")).unwrap_or_default()
}

enum Job {
    Idle,
    /// In placement: sites around the command centre are tried in turn.
    Place {
        item: usize,
        plan: usize,
        candidate: usize,
    },
    /// The army is being selected for a wave.
    Wave {
        clicked: bool,
        since: u32,
    },
}

pub(super) struct GameTest {
    pub limit: u32,
    job: Job,
    next_action: u32,
    /// The template each build-order item made, once placed.
    plans: [Option<usize>; 4],
    /// Items given up on (no button or no site).
    skipped: [bool; 4],
    labels_logged: bool,
    /// The object the script is trying to select, and since when.
    selecting: Option<(ObjectId, u32)>,
    next_factory: usize,
    next_wave: u32,
    last_shot: u32,
    shots: u32,
    /// Each object's health at the last snapshot, and where and when
    /// something was last hurt in the human's sight.
    health: HashMap<ObjectId, f32>,
    hurt: Option<([f32; 2], u32)>,
    /// A picture is due at this frame, under this name.
    due: Option<(u32, String)>,
    construction_shot: bool,
    damage_shot: bool,
    laser_shot: bool,
    next_status: u32,
    // What happened.
    placed: u32,
    trained: u32,
    waves: u32,
    select_misses: u32,
    site_failures: u32,
    scrolled_without_radar: u32,
    lost_structures: u32,
    peak_army: usize,
    notes: Vec<String>,
    // Pace.
    pace_frame: u32,
    pace_at: Instant,
    /// The slowest ten seconds: logic frames per second.
    slowest_logic: f32,
    logic_asked: f32,
    pub redraws: u32,
    pub redraw_total: f32,
    pub redraw_worst: f32,
    pub redraw_slow: u32,
    /// Draws that showed a pose blended between logic frames.
    pub blended: u32,
    started: Instant,
    /// The report, once the game is over or the limit is reached.
    pub done: Option<String>,
    pub end_shot: bool,
    /// At the frame limit the cursor rests on an object of the human's
    /// so the end picture shows its tooltip and health bar: since when.
    hover_since: Option<Instant>,
}

impl GameTest {
    pub(super) fn new(limit: u32, speed: f32) -> Self {
        Self {
            limit,
            job: Job::Idle,
            next_action: 30,
            plans: [None; 4],
            skipped: [false; 4],
            labels_logged: false,
            selecting: None,
            next_factory: 0,
            next_wave: 0,
            last_shot: 0,
            shots: 0,
            health: HashMap::new(),
            hurt: None,
            due: None,
            construction_shot: false,
            damage_shot: false,
            laser_shot: false,
            next_status: 900,
            placed: 0,
            trained: 0,
            waves: 0,
            select_misses: 0,
            site_failures: 0,
            scrolled_without_radar: 0,
            lost_structures: 0,
            peak_army: 0,
            notes: Vec::new(),
            pace_frame: 0,
            pace_at: Instant::now(),
            slowest_logic: f32::MAX,
            logic_asked: 30.0 * speed,
            redraws: 0,
            redraw_total: 0.0,
            redraw_worst: 0.0,
            redraw_slow: 0,
            blended: 0,
            started: Instant::now(),
            done: None,
            end_shot: false,
            hover_since: None,
        }
    }

    fn note(&mut self, frame: u32, text: String) {
        eprintln!("game-test: frame {frame}: {text}");
        self.notes.push(format!("{frame}: {text}"));
    }

    pub(super) fn report(&self, frame: u32, how: &str) -> String {
        let wall = self.started.elapsed().as_secs_f32();
        format!(
            "{how} at frame {frame} ({:.0} s of game in {wall:.0} s); placed {} structures, \
             queued {} units, peak army {}, {} waves, {} fight screenshots; lost structures {}; \
             select misses {}, site failures {}, scrolls without radar {}; slowest logic \
             {:.0} frames/s of {:.0} asked; {} redraws taking {:.2} ms on average, worst {:.0} ms, {} over 33 ms; \
             {:.1} draws/s for {:.1} logic frames/s, {} blended; {} MB resident",
            frame as f32 / 30.0,
            self.placed,
            self.trained,
            self.peak_army,
            self.waves,
            self.shots,
            self.lost_structures,
            self.select_misses,
            self.site_failures,
            self.scrolled_without_radar,
            if self.slowest_logic == f32::MAX {
                0.0
            } else {
                self.slowest_logic
            },
            self.logic_asked,
            self.redraws,
            self.redraw_total * 1000.0 / self.redraws.max(1) as f32,
            self.redraw_worst * 1000.0,
            self.redraw_slow,
            self.redraws as f32 / wall.max(1e-3),
            frame as f32 / wall.max(1e-3),
            self.blended,
            resident_mb(),
        )
    }
}

impl App {
    /// One snapshot's turn of the scripted game.
    pub(super) fn game_step(&mut self) {
        let Some(mut game) = self.game.take() else {
            return;
        };
        self.game_tick(&mut game);
        self.game = Some(game);
    }

    /// The camera looks at `p`: a left click on the radar, or without a
    /// radar a scroll (the camera is put there).
    fn game_look(&mut self, game: &mut GameTest, p: [f32; 2]) {
        let has_radar = self.latest.as_ref().is_some_and(|l| l.has_radar);
        match self.radar_panel {
            Some(panel) if has_radar => {
                self.click_at(radar::to_panel(&panel, self.extent, p));
            }
            _ => {
                game.scrolled_without_radar += 1;
                if let Some(camera) = &mut self.camera {
                    camera.target = p;
                }
            }
        }
    }

    /// Where `o` can be clicked: on the screen and clear of the bar and
    /// the radar.
    fn game_pixel(&self, o: &PickObject) -> Option<[f32; 2]> {
        let view = self.view()?;
        let px = self.screen_point(&view, o.center)?;
        (self.hud_hit(px).is_none() && self.radar_point(px).is_none() && px[1] > 30.0).then_some(px)
    }

    /// Works towards `o` being the selection: looks at it, then clicks it.
    /// True once it is.
    fn game_select(&mut self, game: &mut GameTest, frame: u32, o: &PickObject) -> bool {
        let selected = self.latest.as_ref().is_some_and(|l| l.selected == [o.id]);
        if selected {
            game.selecting = None;
            return true;
        }
        match game.selecting {
            Some((id, since)) if id == o.id && frame > since + 90 => {
                game.select_misses += 1;
                let px = self.game_pixel(o);
                let picked = px.and_then(|px| self.pick(px)).map(|p| p.id);
                let target = self.camera.map(|c| c.target);
                let now = self.latest.as_ref().map(|l| l.selected.clone());
                game.note(
                    frame,
                    format!(
                        "clicking object {id} did not select it (at {:.0},{:.0}; camera {target:?}; pixel {px:?} picks {picked:?}; selected {now:?})",
                        o.position[0], o.position[1]
                    ),
                );
                game.selecting = None;
                // Look again and retry from scratch.
                self.game_look(game, [o.position[0], o.position[1]]);
            }
            Some((id, _)) if id == o.id => {}
            _ => game.selecting = Some((o.id, frame)),
        }
        let near = self.camera.is_some_and(|c| {
            (c.target[0] - o.position[0]).hypot(c.target[1] - o.position[1]) < 60.0
        });
        match self.game_pixel(o) {
            Some(px) if near => self.click_at(px),
            _ => self.game_look(game, [o.position[0], o.position[1]]),
        }
        false
    }

    fn game_tick(&mut self, game: &mut GameTest) {
        let Some(latest) = self.latest.as_ref() else {
            return;
        };
        let frame = latest.frame;
        if game.done.is_some() {
            return;
        }
        // The pace of the logic, in ten-second windows.
        let elapsed = game.pace_at.elapsed().as_secs_f32();
        if elapsed >= 10.0 {
            if game.pace_frame > 0 {
                let rate = (frame - game.pace_frame) as f32 / elapsed;
                game.slowest_logic = game.slowest_logic.min(rate);
            }
            game.pace_frame = frame;
            game.pace_at = Instant::now();
        }
        if let Some(outcome) = self.ended {
            if lock(&self.shared.status).grace_done {
                game.done = Some(game.report(frame, outcome.label()));
                self.capture = Some(end_shot(self.screenshot.as_deref()));
                game.end_shot = true;
            }
            return;
        }
        if frame >= game.limit {
            // The cursor on one of the human's structures that is not
            // selected (it keeps still, and its bar shows for the
            // mouse-over alone), held past the tooltip's delay and sweep.
            let wait = self.tip_style.delay_ms + self.tip_style.fill_ms + 200;
            match game.hover_since {
                None => {
                    let own: Vec<PickObject> = latest
                        .objects
                        .iter()
                        .filter(|o| o.own && o.structure && !latest.selected.contains(&o.id))
                        .cloned()
                        .collect();
                    if let Some(px) = own.iter().find_map(|o| self.game_pixel(o)) {
                        self.cursor = px;
                        self.mouse_moved_since_draw = true;
                        self.mouse_moved();
                    }
                    game.hover_since = Some(Instant::now());
                    return;
                }
                Some(since) if since.elapsed().as_millis() < u128::from(wait) => return,
                Some(_) => {}
            }
            game.done = Some(game.report(frame, "no result by the frame limit"));
            self.capture = Some(end_shot(self.screenshot.as_deref()));
            game.end_shot = true;
            return;
        }
        // What was hurt since the last snapshot, where the human sees it.
        for o in latest.objects.iter().filter(|o| o.own || o.enemy) {
            let before = game.health.insert(o.id, o.health);
            if o.on_radar && before.is_some_and(|b| o.health < b - 0.001) {
                game.hurt = Some(([o.position[0], o.position[1]], frame));
            }
        }
        if self.capture.is_some() || frame < game.next_action {
            return;
        }
        game.next_action = frame + ACTION_GAP;

        let own: Vec<PickObject> = latest.objects.iter().filter(|o| o.own).cloned().collect();
        let enemies: Vec<PickObject> = latest.objects.iter().filter(|o| o.enemy).cloned().collect();
        let computer_at = latest.computer.first().map(|(_, p)| [p[0], p[1]]);
        let army: Vec<PickObject> = own
            .iter()
            .filter(|o| o.can_attack && !o.structure && !o.dozer && o.selectable)
            .cloned()
            .collect();
        game.peak_army = game.peak_army.max(army.len());
        let money = latest.money;
        let selected = latest.selected.clone();
        let bar = latest.bar.clone();
        let answer = self.placement_answer().cloned();
        let centre = own
            .iter()
            .find(|o| o.command_center)
            .or_else(|| own.iter().find(|o| o.structure))
            .map(|o| o.position);

        // A picture that was set up a few frames ago.
        if let Some((when, name)) = game.due.clone() {
            if frame >= when {
                game.due = None;
                self.capture = self.screenshot.as_ref().map(|p| suffixed(p, &name));
                game.note(frame, format!("screenshot {name}"));
            }
            return;
        }
        if frame >= game.next_status {
            game.next_status = frame + 900;
            let structures = own.iter().filter(|o| o.structure).count();
            let theirs = enemies.iter().filter(|o| o.structure).count();
            game.note(
                frame,
                format!(
                    "status: ${money}, {structures} structures, army {}, enemy structures {theirs}, enemy units {}; {} objects, {} models, {} bones, {} sprites, {} MB",
                    army.len(),
                    enemies.len() - theirs,
                    latest.objects.len(),
                    latest.drawn.models.len(),
                    latest.drawn.palette.len(),
                    latest.drawn.sprites.len(),
                    resident_mb()
                ),
            );
        }
        if matches!(game.job, Job::Idle) {
            // A fight in sight is worth a picture: look there, then take it
            // a moment later.
            let fight = game
                .hurt
                .filter(|(_, when)| frame < when + 20 && frame >= game.last_shot + SHOT_GAP)
                .filter(|_| game.shots < MAX_SHOTS);
            let site = own
                .iter()
                .find(|o| o.structure && o.under_construction)
                .filter(|_| !game.construction_shot && game.placed >= 2);
            let damaged = latest_damaged(&own, &enemies).filter(|_| !game.damage_shot);
            let shot = if let Some((at, _)) = fight {
                game.shots += 1;
                game.last_shot = frame;
                Some((at, format!("fight{}", game.shots)))
            } else if let Some(o) = site {
                game.construction_shot = true;
                Some(([o.position[0], o.position[1]], "construction".to_owned()))
            } else if let Some(at) = damaged {
                game.damage_shot = true;
                Some((at, "damaged".to_owned()))
            } else if let Some(at) = latest.laser.filter(|_| !game.laser_shot) {
                game.laser_shot = true;
                Some((at, "laser".to_owned()))
            } else {
                None
            };
            if let Some((at, name)) = shot {
                self.game_look(game, at);
                game.due = Some((frame + 12, name));
                return;
            }
        }

        match game.job {
            Job::Place {
                item,
                plan,
                candidate,
            } => {
                if self.placement.is_none() {
                    game.note(
                        frame,
                        format!("{}: placement ended by itself", ORDER[item].0),
                    );
                    game.job = Job::Idle;
                    return;
                }
                if candidate >= 72 {
                    game.site_failures += 1;
                    game.skipped[item] = true;
                    game.note(
                        frame,
                        format!("{}: no legal site in 72 tries", ORDER[item].0),
                    );
                    self.placement = None;
                    game.job = Job::Idle;
                    return;
                }
                let Some(c) = centre else {
                    return;
                };
                let ring = 130.0 + (candidate / 12) as f32 * 35.0;
                let a =
                    ((candidate % 12) as f32 + (item as f32) * 0.37) / 12.0 * std::f32::consts::TAU;
                let site = [c[0] + ring * a.cos(), c[1] + ring * a.sin(), c[2]];
                let px = self
                    .view()
                    .and_then(|v| self.screen_point(&v, site))
                    .filter(|px| {
                        self.hud_hit(*px).is_none()
                            && self.radar_point(*px).is_none()
                            && px[1] > 30.0
                    });
                let next = Job::Place {
                    item,
                    plan,
                    candidate: candidate + 1,
                };
                let Some(px) = px else {
                    game.job = next;
                    game.next_action = frame + 1;
                    return;
                };
                let current = self.placement.as_ref().and_then(|p| p.at);
                let here =
                    current.is_some_and(|c| self.ground(px).is_some_and(|g| flat(c, g) < 0.5));
                if !here {
                    self.cursor = px;
                    self.mouse_moved();
                    game.next_action = frame + 2;
                } else if let Some(answer) = answer {
                    if answer.legal {
                        self.click_at(px);
                        game.plans[item] = Some(plan);
                        game.placed += 1;
                        game.note(
                            frame,
                            format!("{} placed (try {}), ${money}", ORDER[item].0, candidate + 1),
                        );
                        game.job = Job::Idle;
                    } else {
                        game.job = next;
                        game.next_action = frame + 1;
                    }
                }
            }
            Job::Wave { clicked, since } => {
                if !clicked {
                    // A click on the first unit and shift-clicks on the
                    // rest of what the screen shows.
                    let mut first = true;
                    for unit in &army {
                        if let Some(px) = self.game_pixel(unit) {
                            self.shift = !first;
                            self.click_at(px);
                            first = false;
                        }
                    }
                    self.shift = false;
                    game.job = Job::Wave {
                        clicked: true,
                        since: frame,
                    };
                    return;
                }
                let picked = selected
                    .iter()
                    .filter(|id| army.iter().any(|u| u.id == **id))
                    .count();
                if picked >= 3 {
                    // The enemy's base: its command centre, else any
                    // structure, else anything of theirs in sight, else
                    // (in the fog) where the computer is, as a player
                    // knows the map's start positions.
                    let target = enemies
                        .iter()
                        .find(|e| e.command_center)
                        .or_else(|| enemies.iter().find(|e| e.structure))
                        .or_else(|| enemies.first())
                        .map(|e| [e.position[0], e.position[1]])
                        .or(computer_at);
                    if let (Some(target), Some(panel)) = (target, self.radar_panel) {
                        // The attack-move key, then a right click on the
                        // radar.
                        self.attack_armed = true;
                        self.cursor = radar::to_panel(&panel, self.extent, target);
                        self.right_down();
                        game.waves += 1;
                        game.note(
                            frame,
                            format!(
                                "wave {}: {picked} of {} units attack-move to {:.0},{:.0}",
                                game.waves,
                                army.len(),
                                target[0],
                                target[1]
                            ),
                        );
                    }
                    game.next_wave = frame + WAVE_GAP;
                    game.job = Job::Idle;
                } else if frame > since + 60 {
                    game.select_misses += 1;
                    game.note(
                        frame,
                        format!(
                            "wave: only {picked} of {} units selected by clicks",
                            army.len()
                        ),
                    );
                    game.next_wave = frame + WAVE_GAP / 3;
                    game.job = Job::Idle;
                }
            }
            Job::Idle => self.game_idle(game, frame, &own, &army, money, &selected, bar.as_ref()),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn game_idle(
        &mut self,
        game: &mut GameTest,
        frame: u32,
        own: &[PickObject],
        army: &[PickObject],
        money: u32,
        selected: &[ObjectId],
        bar: Option<&crate::controlbar::Bar>,
    ) {
        // A structure of the order that is gone is to be built again.
        for (item, order) in ORDER.iter().enumerate() {
            if let Some(plan) = game.plans[item] {
                if !own.iter().any(|o| o.template == plan) {
                    game.plans[item] = None;
                    game.lost_structures += 1;
                    game.note(frame, format!("{} was lost", order.0));
                }
            }
        }
        let building = own.iter().any(|o| o.structure && o.under_construction);
        let next_item = (0..ORDER.len()).find(|&i| game.plans[i].is_none() && !game.skipped[i]);
        let dozer = own.iter().find(|o| o.dozer);
        let centre = own.iter().find(|o| o.command_center);

        // The army goes when it is big enough.
        // Those still at the base: the rest are already out fighting.
        let base = centre.or_else(|| own.iter().find(|o| o.structure));
        let home: Vec<&PickObject> = army
            .iter()
            .filter(|u| base.is_some_and(|b| flat(u.position, b.position) < 350.0))
            .collect();
        if home.len() >= WAVE_SIZE && frame >= game.next_wave {
            let n = home.len() as f32;
            let mid = [
                home.iter().map(|u| u.position[0]).sum::<f32>() / n,
                home.iter().map(|u| u.position[1]).sum::<f32>() / n,
            ];
            let looking = self
                .camera
                .is_some_and(|c| (c.target[0] - mid[0]).hypot(c.target[1] - mid[1]) < 40.0);
            if looking {
                game.job = Job::Wave {
                    clicked: false,
                    since: frame,
                };
            } else {
                self.game_look(game, mid);
            }
            return;
        }

        // The build order, while the dozer is free.
        if let (Some(item), Some(dozer), false) = (next_item, dozer, building) {
            if !self.game_select(game, frame, dozer) {
                return;
            }
            let Some(bar) = bar.filter(|b| b.object == dozer.id) else {
                return;
            };
            if !game.labels_logged {
                game.labels_logged = true;
                let labels: Vec<String> = bar
                    .buttons
                    .iter()
                    .map(|b| format!("{}{}", b.label, if b.enabled { "" } else { " (off)" }))
                    .collect();
                game.note(frame, format!("dozer bar: {}", labels.join(", ")));
            }
            let button = bar.buttons.iter().position(|b| {
                matches!(b.action, Action::Construct { .. })
                    && ORDER[item].1.iter().any(|k| squash(&b.label).contains(k))
            });
            match button {
                None => {
                    game.skipped[item] = true;
                    game.note(
                        frame,
                        format!("{}: no such button on the dozer", ORDER[item].0),
                    );
                }
                Some(i) if bar.buttons[i].enabled => {
                    // Look at the base first: the sites are around it.
                    if let Some(c) = centre.or(Some(dozer)) {
                        let at = [c.position[0], c.position[1]];
                        let looking = self.camera.is_some_and(|cam| {
                            (cam.target[0] - at[0]).hypot(cam.target[1] - at[1]) < 20.0
                        });
                        if !looking {
                            self.game_look(game, at);
                            return;
                        }
                    }
                    let Action::Construct { plan, .. } = bar.buttons[i].action else {
                        return;
                    };
                    if let Some(r) = self.layout.buttons.get(i).copied() {
                        self.click_at([r[0] + r[2] / 2.0, r[1] + r[3] / 2.0]);
                    }
                    if self.placement.is_some() {
                        game.job = Job::Place {
                            item,
                            plan,
                            candidate: 0,
                        };
                    } else {
                        game.note(
                            frame,
                            format!("{}: the button did not start placement", ORDER[item].0),
                        );
                    }
                }
                // Not affordable or not allowed yet: wait.
                Some(_) => game.next_action = frame + 30,
            }
            return;
        }
        // No dozer: the command centre makes one.
        let factories: Vec<&PickObject> = match (dozer, centre) {
            (None, Some(c)) if next_item.is_some() => vec![c],
            _ => [1usize, 3]
                .iter()
                .filter_map(|&i| game.plans[i])
                .filter_map(|plan| {
                    own.iter()
                        .find(|o| o.template == plan && !o.under_construction)
                })
                .collect(),
        };
        if factories.is_empty() {
            return;
        }
        let factory = factories[game.next_factory % factories.len()];
        if !self.game_select(game, frame, factory) {
            return;
        }
        let Some(bar) = bar.filter(|b| b.object == factory.id && selected == [factory.id]) else {
            return;
        };
        let wanted = |label: &str| {
            let l = squash(label);
            if factory.command_center {
                l.contains("DOZER") || l.contains("WORKER")
            } else {
                !NOT_ARMY.iter().any(|k| l.contains(k))
            }
        };
        let choice = bar
            .buttons
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                b.enabled
                    && matches!(b.action, Action::Build { .. })
                    && wanted(&b.label)
                    && b.cost.max(0) as u32 <= money
            })
            .max_by_key(|(_, b)| b.cost)
            .map(|(i, _)| i);
        if let (Some(i), true) = (choice, bar.queue.len() < 2) {
            if let Some(r) = self.layout.buttons.get(i).copied() {
                self.click_at([r[0] + r[2] / 2.0, r[1] + r[3] / 2.0]);
                game.trained += 1;
                if game.trained <= 3 || game.trained.is_multiple_of(10) {
                    game.note(
                        frame,
                        format!(
                            "queued {} (${}) at {}, ${money}",
                            bar.buttons[i].label, bar.buttons[i].cost, bar.name
                        ),
                    );
                }
            }
        }
        game.next_factory += 1;
        game.next_action = frame + 45;
    }
}
