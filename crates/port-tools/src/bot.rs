//! A scripted opponent for the human seat of [`crate::headless::run_skirmish`],
//! for soak runs. It plays only through the `GameMessage`s a client sends
//! (selection, `MSG_DOZER_CONSTRUCT`, `MSG_QUEUE_UNIT_CREATE`,
//! `MSG_DO_ATTACKMOVETO`) and reads the logic's state with the
//! `iron_dunes_logic::client` queries; it never changes the logic directly.
//!
//! The plan: one structure at a time from the dozer's buttons, in the order
//! power, barracks, supply centre, war factory, power, then more of each
//! factory as money allows; every finished factory keeps two of its first
//! makeable combat units queued; every 300 frames, once six combat units
//! stand (or from frame 9000 on), all of them attack-move to the nearest
//! known enemy structure, else the enemy's start.

use crate::headless::LiveFrame;
use iron_dunes_data::command::GUI_COMMAND_NAMES;
use iron_dunes_data::thing::KIND_OF_NAMES;
use iron_dunes_logic::client;
use iron_dunes_logic::command_list::GameMessage;
use iron_dunes_logic::dispatch::economy::{MSG_DOZER_CONSTRUCT, MSG_QUEUE_UNIT_CREATE};
use iron_dunes_logic::dispatch::selection::MSG_CREATE_SELECTED_GROUP;
use iron_dunes_logic::object::{
    NewObjectContext, ObjectId, ObjectList, OBJECT_STATUS_DESTROYED,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use std::collections::HashMap;
use std::io;

/// `MSG_DO_ATTACKMOVETO` (`GameMessage.h`; private to the dispatcher).
const MSG_DO_ATTACKMOVETO: i32 = 1069;

/// The bot looks at the game this often.
const THINK_EVERY: u32 = 15;
/// A construction order not started by then is given up.
const BUILD_TIMEOUT: u32 = 900;

fn kind_bit(name: &str) -> u128 {
    1 << KIND_OF_NAMES
        .iter()
        .position(|k| *k == name)
        .expect("a KindOf name")
}

/// The structures the bot builds, in order, by `KindOf`; the cycle at the
/// end repeats.
const OPENING: [&str; 5] = [
    "FS_POWER",
    "FS_BARRACKS",
    "FS_SUPPLY_CENTER",
    "FS_WARFACTORY",
    "FS_POWER",
];
const LATER: [&str; 3] = ["FS_WARFACTORY", "FS_BARRACKS", "FS_POWER"];

#[derive(Debug, Default, Clone, Copy)]
pub struct BotStats {
    pub structures_ordered: u32,
    pub units_queued: u32,
    pub attacks: u32,
}

#[derive(Debug, Default)]
pub struct Bot {
    /// A construction under way: the plan and the frame it was ordered.
    building: Option<(usize, u32, usize)>,
    /// How far through `OPENING` and then `LATER` the plan is.
    step: usize,
    /// Steps skipped because the dozer has no such button.
    skipped: u32,
    production_ids: HashMap<ObjectId, u32>,
    enemy_start: Option<[f32; 3]>,
    pub stats: BotStats,
}

/// One object as the bot sees it.
struct Seen {
    index: usize,
    id: ObjectId,
    template: usize,
    position: [f32; 3],
    kind: u128,
    building: bool,
}

fn owner(ctx: &NewObjectContext<'_>, list: &ObjectList, index: usize) -> usize {
    let team = &ctx.teams.teams[list.objects[index].team];
    ctx.teams.prototypes[team.prototype].owner
}

fn flat(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

impl Bot {
    fn objects(list: &ObjectList, ctx: &NewObjectContext<'_>, player: usize) -> Vec<Seen> {
        list.registered
            .iter()
            .copied()
            .filter(|&i| {
                let o = &list.objects[i];
                o.status & OBJECT_STATUS_DESTROYED == 0
                    && !o.effectively_dead
                    && o.contained_by.is_none()
                    && owner(ctx, list, i) == player
            })
            .map(|i| {
                let o = &list.objects[i];
                Seen {
                    index: i,
                    id: o.id,
                    template: o.template,
                    position: o.position,
                    kind: ctx.things.templates[o.template].kind_of,
                    building: o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0,
                }
            })
            .collect()
    }

    fn select(frame: &mut LiveFrame<'_, '_>, ids: &[ObjectId]) {
        let mut m = GameMessage::new(MSG_CREATE_SELECTED_GROUP, frame.human as i32);
        m.append_boolean_argument(true);
        for &id in ids {
            m.append_object_id_argument(id);
        }
        frame.commands.append(m);
    }

    /// The bot's moves for this frame, appended to its command list.
    pub fn think(&mut self, frame: &mut LiveFrame<'_, '_>) -> io::Result<()> {
        let now = frame.ctx.frame;
        if self.enemy_start.is_none() {
            let enemy = Self::objects(frame.list, frame.ctx, frame.computer);
            self.enemy_start = enemy
                .iter()
                .find(|o| o.kind & kind_bit("COMMANDCENTER") != 0)
                .or(enemy.first())
                .map(|o| o.position);
        }
        // A construction order in frame 0 places the structure but its
        // dozer never builds it (see the forkAT5 note), so the bot waits a
        // second; `IRON_DUNES_BOT_START=0` reproduces that.
        let start = std::env::var("IRON_DUNES_BOT_START")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(30);
        if !now.is_multiple_of(THINK_EVERY) || now < start {
            return Ok(());
        }
        let mine = Self::objects(frame.list, frame.ctx, frame.human);
        if std::env::var_os("IRON_DUNES_BOT_TRACE").is_some() && now.is_multiple_of(300) {
            let names: Vec<(String, bool)> = mine
                .iter()
                .map(|o| {
                    let name = &frame.ctx.things.templates[o.template].name;
                    (String::from_utf8_lossy(name).into_owned(), o.building)
                })
                .collect();
            eprintln!(
                "bot: frame {now} step {} building {:?} mine {names:?}",
                self.step, self.building
            );
        }
        self.construct(frame, &mine, now)?;
        self.produce(frame, &mine);
        if now.is_multiple_of(300) {
            self.attack(frame, &mine, now);
        }
        Ok(())
    }

    fn construct(
        &mut self,
        frame: &mut LiveFrame<'_, '_>,
        mine: &[Seen],
        now: u32,
    ) -> io::Result<()> {
        if let Some((plan, since, count)) = self.building {
            let placed = mine.iter().filter(|o| o.template == plan).count();
            let unfinished = mine.iter().any(|o| o.template == plan && o.building);
            if placed > count && !unfinished {
                self.building = None;
                self.step += 1;
            } else if placed == count && now > since + BUILD_TIMEOUT {
                // Never started (blocked site, no money): try the next.
                self.building = None;
                self.step += 1;
            } else {
                return Ok(());
            }
        }
        let Some(dozer) = mine
            .iter()
            .find(|o| o.kind & kind_bit("DOZER") != 0 && !o.building)
        else {
            return Ok(());
        };
        let want = if self.step < OPENING.len() {
            OPENING[self.step]
        } else {
            LATER[(self.step - OPENING.len()) % LATER.len()]
        };
        let (list, ctx) = (&*frame.list, &mut *frame.ctx);
        let player = frame.human;
        let money = i64::from(ctx.players.players[player].money);
        let mut choice = None;
        for b in client::command_buttons(list, ctx, dozer.index) {
            let button = &ctx.commands.buttons[b];
            if GUI_COMMAND_NAMES[button.command] != "DOZER_CONSTRUCT" {
                continue;
            }
            let Some(thing) = button.thing_template else {
                continue;
            };
            if ctx.things.templates[thing].kind_of & kind_bit(want) == 0 {
                continue;
            }
            if !client::is_possible_to_make_unit(list, ctx, dozer.index, thing) {
                continue;
            }
            let cost = client::cost_to_build(ctx, player, thing);
            if money < i64::from(cost) {
                // The right building, not yet affordable: wait for it.
                return Ok(());
            }
            choice = Some(thing);
            break;
        }
        let Some(plan) = choice else {
            // No such button (GLA has no power plant): the next step.
            self.step += 1;
            self.skipped += 1;
            return Ok(());
        };
        // Sites on rings around the command centre (else the dozer).
        let centre = mine
            .iter()
            .find(|o| o.kind & kind_bit("COMMANDCENTER") != 0)
            .map_or(dozer.position, |o| o.position);
        let angle = ctx.things.templates[plan].placement_view_angle;
        let mut site = None;
        'rings: for ring in 0..10 {
            let r = 110.0 + ring as f32 * 35.0;
            for k in 0..16 {
                let a = (k as f32 + ring as f32 * 0.5) / 16.0 * std::f32::consts::TAU;
                let (x, y) = (centre[0] + r * a.cos(), centre[1] + r * a.sin());
                let z = ctx
                    .terrain
                    .and_then(|t| t.surface_height(x, y).ok())
                    .unwrap_or(centre[2]);
                let pos = [x, y, z];
                if client::is_placement_legal(list, ctx, pos, plan, angle, dozer.index)? {
                    site = Some(pos);
                    break 'rings;
                }
            }
        }
        let Some(pos) = site else {
            self.step += 1;
            return Ok(());
        };
        let template_id = ctx.things.templates[plan].template_id;
        let count = mine.iter().filter(|o| o.template == plan).count();
        let dozer_id = dozer.id;
        Self::select(frame, &[dozer_id]);
        let mut m = GameMessage::new(MSG_DOZER_CONSTRUCT, player as i32);
        m.append_integer_argument(i32::from(template_id));
        m.append_location_argument(pos);
        m.append_real_argument(angle);
        frame.commands.append(m);
        self.building = Some((plan, now, count));
        self.stats.structures_ordered += 1;
        Ok(())
    }

    fn produce(&mut self, frame: &mut LiveFrame<'_, '_>, mine: &[Seen]) {
        let factories = kind_bit("FS_BARRACKS") | kind_bit("FS_WARFACTORY");
        let skip = kind_bit("DOZER") | kind_bit("HARVESTER");
        for factory in mine
            .iter()
            .filter(|o| o.kind & factories != 0 && !o.building)
        {
            let (list, ctx) = (&*frame.list, &mut *frame.ctx);
            let player = frame.human;
            let Some(production) =
                iron_dunes_logic::production::production(list, ctx, factory.index)
            else {
                continue;
            };
            if production.queue.len() >= 2 {
                continue;
            }
            let mut next = production.unique_id;
            for entry in &production.queue {
                next = next.max(entry.production_id.wrapping_add(1));
            }
            let money = i64::from(ctx.players.players[player].money);
            let mut unit = None;
            for b in client::command_buttons(list, ctx, factory.index) {
                let button = &ctx.commands.buttons[b];
                if GUI_COMMAND_NAMES[button.command] != "UNIT_BUILD" {
                    continue;
                }
                let Some(thing) = button.thing_template else {
                    continue;
                };
                if ctx.things.templates[thing].kind_of & skip != 0 {
                    continue;
                }
                let cost = client::cost_to_build(ctx, player, thing);
                if client::is_possible_to_make_unit(list, ctx, factory.index, thing)
                    && money >= i64::from(cost)
                {
                    unit = Some(thing);
                    break;
                }
            }
            let Some(unit) = unit else {
                continue;
            };
            let template_id = ctx.things.templates[unit].template_id;
            let counter = self.production_ids.entry(factory.id).or_insert(0);
            let id = (*counter).max(next);
            *counter = id.wrapping_add(1);
            Self::select(frame, &[factory.id]);
            let mut m = GameMessage::new(MSG_QUEUE_UNIT_CREATE, player as i32);
            m.append_integer_argument(i32::from(template_id));
            m.append_integer_argument(id as i32);
            frame.commands.append(m);
            self.stats.units_queued += 1;
        }
    }

    fn attack(&mut self, frame: &mut LiveFrame<'_, '_>, mine: &[Seen], now: u32) {
        let not_army = kind_bit("STRUCTURE") | kind_bit("DOZER") | kind_bit("HARVESTER");
        let selectable = kind_bit("SELECTABLE");
        let army: Vec<&Seen> = mine
            .iter()
            .filter(|o| o.kind & not_army == 0 && o.kind & selectable != 0)
            .collect();
        if army.len() < 6 && !(now >= 9000 && !army.is_empty()) {
            return;
        }
        let from = army[0].position;
        let enemy = Self::objects(frame.list, frame.ctx, frame.computer);
        let target = enemy
            .iter()
            .filter(|o| o.kind & kind_bit("STRUCTURE") != 0)
            .min_by(|a, b| flat(a.position, from).total_cmp(&flat(b.position, from)))
            .map(|o| o.position)
            .or(self.enemy_start);
        let Some(target) = target else {
            return;
        };
        let ids: Vec<ObjectId> = army.iter().map(|o| o.id).collect();
        Self::select(frame, &ids);
        let mut m = GameMessage::new(MSG_DO_ATTACKMOVETO, frame.human as i32);
        m.append_location_argument(target);
        frame.commands.append(m);
        self.stats.attacks += 1;
    }
}
