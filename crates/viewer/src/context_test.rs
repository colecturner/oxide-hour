//! `context-test`: the scripted check of `play`'s context commands and
//! command bar, headless. It plays the human seat of a skirmish (USA
//! against an easy USA computer) through the same paths the window uses:
//! selection messages, world clicks evaluated by `context::run_clicks`
//! against the frame's starting state, and the buttons `build_bar` shows,
//! pressed through `controlbar::button_message` or a target mode. Each
//! step checks the messages the click made and then the logic's answer
//! (a unit inside, health back, a structure finished). A step whose target
//! the map does not offer is reported as skipped.

use crate::context::{
    self, Click, Event, Pending, MSG_ADD_WAYPOINT, MSG_DOCK, MSG_DO_ATTACKMOVETO,
    MSG_DO_FORCEMOVETO, MSG_DO_FORCE_ATTACK_OBJECT, MSG_DO_GUARD_POSITION, MSG_DO_MOVETO,
    MSG_DO_REPAIR, MSG_DO_SPECIAL_POWER_AT_OBJECT, MSG_ENTER, MSG_GET_HEALED, MSG_GET_REPAIRED,
    MSG_RESUME_CONSTRUCTION, MSG_SET_RALLY_POINT,
};
use crate::controlbar::{self, Action, Bar, ImageLoader};
use crate::generals;
use crate::select_rules::{self, Candidate, Relation};
use oxide_hour_data::command::GUI_COMMAND_NAMES;
use oxide_hour_data::thing::KIND_OF_NAMES;
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::body;
use oxide_hour_logic::client;
use oxide_hour_logic::client_action::{self, Availability, Rule};
use oxide_hour_logic::command_list::{GameMessage, MessageArgument, MSG_DO_STOP};
use oxide_hour_logic::dispatch::economy::{MSG_DOZER_CONSTRUCT, MSG_QUEUE_UNIT_CREATE};
use oxide_hour_logic::dispatch::selection::{
    MSG_CREATE_SELECTED_GROUP, MSG_DESTROY_SELECTED_GROUP,
};
use oxide_hour_logic::object::{
    NewObjectContext, ObjectId, ObjectList, OBJECT_STATUS_DESTROYED,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use oxide_hour_logic::player::Relationship;
use oxide_hour_tools::headless::{
    run_skirmish, InstallPaths, LiveFrame, ScenarioOptions, Seat, SkirmishOptions,
};
use std::io;

pub struct ContextTestArgs {
    pub map: Option<String>,
    pub seed: u32,
}

/// A step gives up after this many frames.
const STEP_TIMEOUT: u32 = 4000;

enum Tick {
    Wait,
    Pass(String),
    Skip(String),
    Fail(String),
}

fn kind_bit(name: &str) -> u128 {
    1 << KIND_OF_NAMES
        .iter()
        .position(|k| *k == name)
        .expect("a KindOf name")
}

fn owner(ctx: &NewObjectContext<'_>, list: &ObjectList, index: usize) -> usize {
    let team = &ctx.teams.teams[list.objects[index].team];
    ctx.teams.prototypes[team.prototype].owner
}

fn alive(list: &ObjectList, i: usize) -> bool {
    let o = &list.objects[i];
    o.status & OBJECT_STATUS_DESTROYED == 0 && !o.effectively_dead
}

fn finished(list: &ObjectList, i: usize) -> bool {
    list.objects[i].status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0
}

fn name(ctx: &NewObjectContext<'_>, list: &ObjectList, i: usize) -> String {
    String::from_utf8_lossy(&ctx.things.templates[list.objects[i].template].name).into_owned()
}

fn flat(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// The human's live objects, outside any container.
fn mine(f: &LiveFrame<'_, '_>) -> Vec<usize> {
    f.list
        .registered
        .iter()
        .copied()
        .filter(|&i| {
            alive(f.list, i)
                && f.list.objects[i].contained_by.is_none()
                && owner(f.ctx, f.list, i) == f.human
        })
        .collect()
}

fn mine_of_kind(f: &LiveFrame<'_, '_>, kind: &str) -> Vec<usize> {
    let bit = kind_bit(kind);
    mine(f)
        .into_iter()
        .filter(|&i| f.ctx.things.templates[f.list.objects[i].template].kind_of & bit != 0)
        .collect()
}

fn mine_named(f: &LiveFrame<'_, '_>, part: &str) -> Vec<usize> {
    mine(f)
        .into_iter()
        .filter(|&i| name(f.ctx, f.list, i).contains(part) && finished(f.list, i))
        .collect()
}

/// How the human stands to an object, as `play` classifies a click's
/// drawables (`isLocallyControlled`, else the relationship to its team).
fn relation(f: &LiveFrame<'_, '_>, i: usize) -> Relation {
    if owner(f.ctx, f.list, i) == f.human {
        return Relation::Mine;
    }
    match f.ctx.players.players[f.human].get_relationship(f.ctx.teams, f.list.objects[i].team) {
        Relationship::Allies => Relation::Ally,
        Relationship::Enemies => Relation::Enemy,
        Relationship::Neutral => Relation::Neutral,
    }
}

fn candidate(f: &LiveFrame<'_, '_>, i: usize) -> Candidate {
    Candidate {
        id: f.list.objects[i].id,
        relation: relation(f, i),
        structure: f.ctx.things.templates[f.list.objects[i].template].kind_of
            & kind_bit("STRUCTURE")
            != 0,
    }
}

/// The logic's selection of the human.
fn selection(f: &LiveFrame<'_, '_>) -> Vec<ObjectId> {
    f.list
        .selections
        .current(f.human)
        .map(|s| s.ids().to_vec())
        .unwrap_or_default()
}

/// The computer's first live selectable object.
fn computer_selectable(f: &LiveFrame<'_, '_>) -> Option<usize> {
    f.list.registered.iter().copied().find(|&i| {
        alive(f.list, i)
            && owner(f.ctx, f.list, i) == f.computer
            && oxide_hour_logic::dispatch::selection::is_selectable(f.list, f.ctx, i)
    })
}

fn health(f: &LiveFrame<'_, '_>, i: usize) -> (f32, f32) {
    let o = &f.list.objects[i];
    (body::health(o), body::max_health(o))
}

fn select(f: &mut LiveFrame<'_, '_>, ids: &[ObjectId]) {
    let mut m = GameMessage::new(MSG_CREATE_SELECTED_GROUP, f.human as i32);
    m.append_boolean_argument(true);
    for &id in ids {
        m.append_object_id_argument(id);
    }
    f.commands.append(m);
}

fn send(f: &mut LiveFrame<'_, '_>, kind: i32) {
    f.commands.append(GameMessage::new(kind, f.human as i32));
}

/// A click evaluated as the window's are, its messages joining the frame.
fn click(f: &mut LiveFrame<'_, '_>, click: Click) -> Option<Event> {
    let (messages, mut events, _) = context::run_clicks(f.list, f.ctx, f.human, vec![click], None);
    for m in messages {
        f.commands.append(m);
    }
    events.pop()
}

fn at(target: Option<ObjectId>, pos: [f32; 3]) -> Click {
    Click {
        target,
        pos,
        waypoint: false,
        force_attack: false,
        attack_move: false,
        force_move: false,
        command: None,
        radar: false,
    }
}

fn expect(event: Option<Event>, kind: i32) -> Result<Event, String> {
    match event {
        Some(e) if e.kinds.contains(&kind) => Ok(e),
        Some(e) => Err(format!(
            "expected message {kind}, the click made {:?} ({})",
            e.kinds,
            e.hint.label()
        )),
        None => Err("the click was not evaluated".into()),
    }
}

/// A target-mode button of `bar` by its `CommandButton` name.
fn target_button(f: &LiveFrame<'_, '_>, bar: &Bar, wanted: &str) -> Option<(usize, Availability)> {
    bar.buttons.iter().find_map(|b| match b.action {
        Action::Target { button } if f.ctx.commands.buttons[button].name == wanted.as_bytes() => {
            Some((button, b.availability))
        }
        _ => None,
    })
}

/// The object's set's `CommandButton` of that name, shown or not.
fn set_button(f: &LiveFrame<'_, '_>, object: usize, wanted: &str) -> Option<usize> {
    client::command_buttons(f.list, f.ctx, object)
        .into_iter()
        .find(|&b| f.ctx.commands.buttons[b].name == wanted.as_bytes())
}

struct Tester {
    fs: FileSystem,
    images: ImageLoader,
    step: usize,
    sub: u32,
    since: u32,
    lines: Vec<String>,
    failures: u32,
    skips: u32,
    /// The objects the script uses.
    dozer: Option<usize>,
    plant: Option<usize>,
    barracks: Option<usize>,
    factory: Option<usize>,
    chinook: Option<usize>,
    humvee: Option<usize>,
    rangers: Vec<usize>,
    /// A construction ordered: its plan and how many there were.
    building: Option<(usize, usize)>,
    remembered: f32,
    text: generals::Text,
    /// The science bought and the points before it.
    bought: Option<(u32, i32)>,
    /// The shortcut's charge first seen, and the frame it was fired.
    charge: Option<f32>,
    fired: Option<u32>,
}

impl Tester {
    fn generals(&mut self, f: &mut LiveFrame<'_, '_>) -> Option<generals::Generals> {
        generals::build(
            f.list,
            f.ctx,
            f.human,
            &mut self.images,
            &mut self.fs,
            &self.text,
        )
    }

    /// The sciences that unlock a power of the human's shortcut bar.
    fn shortcut_sciences(f: &LiveFrame<'_, '_>) -> Vec<u32> {
        let ctx = &*f.ctx;
        let Some(t) = ctx.players.players[f.human].template else {
            return Vec::new();
        };
        let t = &ctx.player_templates.templates[t];
        let Some(set) = ctx.commands.find_set(&t.special_power_shortcut_command_set) else {
            return Vec::new();
        };
        ctx.commands.sets[set]
            .buttons
            .iter()
            .flatten()
            .filter_map(|&b| ctx.commands.buttons[b].special_power.as_deref())
            .filter_map(|p| ctx.special_powers.find(p))
            .map(|p| p.required_science)
            .collect()
    }

    /// Buys a rank 1 science through the window's button, then checks the
    /// logic granted it and took the point.
    fn purchase_step(&mut self, f: &mut LiveFrame<'_, '_>) -> Tick {
        let Some(g) = self.generals(f) else {
            return Tick::Fail("no general for the human".into());
        };
        let Some(purchase) = &g.purchase else {
            return Tick::Fail("the human's template has no purchase command sets".into());
        };
        let p = &f.ctx.players.players[f.human];
        match self.bought {
            None => {
                let wanted = Self::shortcut_sciences(f);
                let enabled: Vec<&generals::ScienceButton> = purchase.ranks[0]
                    .iter()
                    .flatten()
                    .filter(|b| b.enabled)
                    .collect();
                let Some(button) = enabled
                    .iter()
                    .find(|b| b.purchase.is_some_and(|s| wanted.contains(&s)))
                    .or(enabled.first())
                else {
                    return Tick::Fail(format!(
                        "rank {} with {} points: no rank 1 button enabled",
                        g.rank, g.points
                    ));
                };
                let mut ui = generals::Ui {
                    open: true,
                    ..Default::default()
                };
                ui.layout = generals::layout(&g, true, 1280.0, 800.0);
                let slot = purchase.ranks[0]
                    .iter()
                    .position(|b| b.as_ref() == Some(button))
                    .expect("a rank 1 button");
                let generals::Press::Send(m) =
                    ui.press(Some(&g), generals::Hit::Science(0, slot), f.human)
                else {
                    return Tick::Fail(format!("{} did not send", button.label));
                };
                self.bought = Some((button.purchase.expect("enabled"), p.science_purchase_points));
                self.remembered = slot as f32;
                let shortcuts: Vec<String> = g
                    .shortcuts
                    .iter()
                    .map(|s| format!("{} {:?}", s.label, s.availability))
                    .collect();
                eprintln!("general's powers: shortcuts before the purchase: {shortcuts:?}");
                f.commands.append(m);
                Tick::Wait
            }
            Some((science, before)) => {
                if !p.has_science(science) {
                    return Tick::Wait;
                }
                let slot = self.remembered as usize;
                let owned = purchase.ranks[0][slot]
                    .as_ref()
                    .is_some_and(|b| b.owned && !b.enabled);
                if !owned || p.science_purchase_points >= before {
                    return Tick::Fail(format!(
                        "science granted, but points {before} -> {} and the button owned {owned}",
                        p.science_purchase_points
                    ));
                }
                let label = purchase.ranks[0][slot]
                    .as_ref()
                    .map_or("", |b| &b.label)
                    .to_owned();
                Tick::Pass(format!(
                    "{}: bought {label} ({before} -> {} points, progress {}%), {} \
                     rank-1/3/8 buttons shown",
                    g.title,
                    p.science_purchase_points,
                    g.progress,
                    purchase.ranks.iter().flatten().flatten().count()
                ))
            }
        }
    }

    /// The bought power's shortcut: its clock while it charges, then a
    /// press (a target mode at the command centre, or the message alone),
    /// and the clock again once it went.
    fn shortcut_step(&mut self, f: &mut LiveFrame<'_, '_>) -> io::Result<Tick> {
        let Some((science, _)) = self.bought else {
            return Ok(Tick::Skip("nothing bought".into()));
        };
        let Some(g) = self.generals(f) else {
            return Ok(Tick::Fail("no general".into()));
        };
        let shortcut = g.shortcuts.iter().find(|s| {
            f.ctx.commands.buttons[s.button]
                .special_power
                .as_deref()
                .and_then(|p| f.ctx.special_powers.find(p))
                .is_some_and(|p| p.required_science == science)
        });
        let now = f.ctx.frame;
        let Some(shortcut) = shortcut.cloned() else {
            if now > self.since + 300 {
                return Ok(Tick::Skip(format!(
                    "no shortcut for the bought science ({} shortcuts shown)",
                    g.shortcuts.len()
                )));
            }
            return Ok(Tick::Wait);
        };
        if let Some(at) = self.fired {
            return Ok(match shortcut.availability {
                Availability::NotReady(p) => Tick::Pass(format!(
                    "{}: first seen at {:.0}%, fired at frame {at}, recharging at {:.0}%",
                    shortcut.label,
                    self.charge.unwrap_or(1.0) * 100.0,
                    p * 100.0
                )),
                _ if now > at + 90 => Tick::Fail(format!(
                    "{} still {:?} after it was fired",
                    shortcut.label, shortcut.availability
                )),
                _ => Tick::Wait,
            });
        }
        if self.charge.is_none() {
            self.charge = Some(match shortcut.availability {
                Availability::NotReady(p) => p,
                _ => 1.0,
            });
            // Nothing selected: a shortcut needs no selection.
            let mut m = GameMessage::new(MSG_DESTROY_SELECTED_GROUP, f.human as i32);
            m.append_boolean_argument(true);
            f.commands.append(m);
            return Ok(Tick::Wait);
        }
        let selected = f
            .list
            .selections
            .current(f.human)
            .map_or(0, |s| s.ids().len());
        if !shortcut.enabled() || selected > 0 {
            return Ok(Tick::Wait);
        }
        let messages = match &shortcut.action {
            generals::ShortcutAction::Target { button, source } => {
                let centre = mine_of_kind(f, "COMMANDCENTER")
                    .first()
                    .map(|&c| f.list.objects[c].position);
                let Some(c) = centre else {
                    return Ok(Tick::Skip("no command centre to aim at".into()));
                };
                let mut click_at = at(None, [c[0] + 120.0, c[1] + 120.0, c[2]]);
                click_at.command = Some(Pending {
                    button: *button,
                    source: *source,
                });
                let outcome = context::evaluate(f.list, f.ctx, f.human, &click_at, true)?;
                // The message's last argument names the most ready source.
                let source_named = outcome.messages.first().is_some_and(|m| {
                    m.arguments.last() == Some(&MessageArgument::ObjectId(*source))
                        && *source != oxide_hour_logic::object::INVALID_ID
                });
                if outcome.messages.is_empty() || !outcome.command_done || !source_named {
                    return Ok(Tick::Fail(format!(
                        "{} at {:?}: {} messages, hint {}, source named {source_named}",
                        shortcut.label,
                        click_at.pos,
                        outcome.messages.len(),
                        outcome.hint.label()
                    )));
                }
                // Aiming it lays `InGameUI.ini`'s radius cursor there.
                let templates = crate::radius_cursor::load(&mut self.fs);
                let pending = click_at.command.expect("set above");
                let aim = [click_at.pos[0], click_at.pos[1]];
                let cursor = crate::radius_cursor::for_pending(
                    f.list,
                    f.ctx,
                    f.human,
                    f.height_map,
                    &templates,
                    pending,
                    aim,
                    |_, _| Some(0),
                );
                if cursor.is_none_or(|d| d.vertices.is_empty()) {
                    return Ok(Tick::Fail(format!(
                        "{}: no radius cursor (type {})",
                        shortcut.label, f.ctx.commands.buttons[*button].radius_cursor
                    )));
                }
                outcome.messages
            }
            _ => generals::shortcut_message(&shortcut, f.human)
                .into_iter()
                .collect(),
        };
        for m in messages {
            f.commands.append(m);
        }
        self.fired = Some(now);
        Ok(Tick::Wait)
    }
}

const STEPS: [&str; 31] = [
    "bar states",
    "general's powers",
    "power shortcut",
    "build power",
    "build barracks",
    "build supply center",
    "rally point",
    "barracks queue",
    "resume construction",
    "dock",
    "force attack",
    "dozer repair",
    "humvee",
    "enter transport",
    "exit button",
    "evacuate button",
    "waypoints",
    "guard button",
    "attack-move button",
    "radar clicks",
    "damage humvee",
    "get repaired",
    "hurt ranger",
    "get healed",
    "force move",
    "weapon buttons",
    "capture building",
    "garrison",
    "select enemy",
    "drag mixed",
    "done",
];

impl Tester {
    fn bar(&mut self, f: &mut LiveFrame<'_, '_>, object: usize) -> Bar {
        controlbar::build_bar(f.list, f.ctx, object, &mut self.images, &mut self.fs)
    }

    fn id(&self, f: &LiveFrame<'_, '_>, object: usize) -> ObjectId {
        f.list.objects[object].id
    }

    /// Orders the dozer to build the first structure of `kind` it can, on
    /// a ring round the command centre, as the soak bot does.
    fn construct(&mut self, f: &mut LiveFrame<'_, '_>, kind: &str) -> io::Result<bool> {
        let Some(dozer) = self.dozer.filter(|&d| alive(f.list, d)) else {
            return Ok(false);
        };
        let player = f.human;
        let mut plan = None;
        for b in client::command_buttons(f.list, f.ctx, dozer) {
            let button = &f.ctx.commands.buttons[b];
            if GUI_COMMAND_NAMES[button.command] != "DOZER_CONSTRUCT" {
                continue;
            }
            let Some(thing) = button.thing_template else {
                continue;
            };
            if f.ctx.things.templates[thing].kind_of & kind_bit(kind) != 0
                && client::is_possible_to_make_unit(f.list, f.ctx, dozer, thing)
                && i64::from(f.ctx.players.players[player].money)
                    >= i64::from(client::cost_to_build(f.ctx, player, thing))
            {
                plan = Some(thing);
                break;
            }
        }
        let Some(plan) = plan else {
            return Ok(false);
        };
        let centre = mine_of_kind(f, "COMMANDCENTER")
            .first()
            .map_or(f.list.objects[dozer].position, |&c| {
                f.list.objects[c].position
            });
        let angle = f.ctx.things.templates[plan].placement_view_angle;
        let mut site = None;
        'rings: for ring in 0..10 {
            let r = 110.0 + ring as f32 * 35.0;
            for k in 0..16 {
                let a = (k as f32 + ring as f32 * 0.5) / 16.0 * std::f32::consts::TAU;
                let (x, y) = (centre[0] + r * a.cos(), centre[1] + r * a.sin());
                let z = f
                    .ctx
                    .terrain
                    .and_then(|t| t.surface_height(x, y).ok())
                    .unwrap_or(centre[2]);
                if client::is_placement_legal(f.list, f.ctx, [x, y, z], plan, angle, dozer)? {
                    site = Some([x, y, z]);
                    break 'rings;
                }
            }
        }
        let Some(pos) = site else {
            return Ok(false);
        };
        let count = mine(f)
            .into_iter()
            .filter(|&i| f.list.objects[i].template == plan)
            .count();
        let dozer_id = self.id(f, dozer);
        select(f, &[dozer_id]);
        let mut m = GameMessage::new(MSG_DOZER_CONSTRUCT, player as i32);
        m.append_integer_argument(i32::from(f.ctx.things.templates[plan].template_id));
        m.append_location_argument(pos);
        m.append_real_argument(angle);
        f.commands.append(m);
        self.building = Some((plan, count));
        Ok(true)
    }

    /// The structure ordered last, once one more stands finished.
    fn built(&self, f: &LiveFrame<'_, '_>) -> Option<usize> {
        let (plan, count) = self.building?;
        let of_plan: Vec<usize> = mine(f)
            .into_iter()
            .filter(|&i| f.list.objects[i].template == plan)
            .collect();
        (of_plan.len() > count && of_plan.iter().all(|&i| finished(f.list, i)))
            .then(|| *of_plan.last().expect("more than none"))
    }

    fn build_step(&mut self, f: &mut LiveFrame<'_, '_>, kind: &str) -> io::Result<Tick> {
        if self.sub == 0 {
            if self.construct(f, kind)? {
                self.sub = 1;
            }
            return Ok(Tick::Wait);
        }
        Ok(match self.built(f) {
            Some(i) => {
                let n = name(f.ctx, f.list, i);
                match kind {
                    "FS_POWER" => self.plant = Some(i),
                    "FS_BARRACKS" => self.barracks = Some(i),
                    _ => {}
                }
                Tick::Pass(n)
            }
            None => Tick::Wait,
        })
    }

    fn step(&mut self, f: &mut LiveFrame<'_, '_>) -> io::Result<Tick> {
        let now = f.ctx.frame;
        let sub = self.sub;
        Ok(match STEPS[self.step] {
            "bar states" => {
                if now < 30 {
                    return Ok(Tick::Wait);
                }
                let Some(&dozer) = mine_of_kind(f, "DOZER").first() else {
                    return Ok(Tick::Fail("no dozer".into()));
                };
                self.dozer = Some(dozer);
                let bar = self.bar(f, dozer);
                let construct: Vec<_> = bar
                    .buttons
                    .iter()
                    .filter(|b| matches!(b.action, Action::Construct { .. }))
                    .collect();
                let available = construct
                    .iter()
                    .filter(|b| b.availability == Availability::Available && b.enabled)
                    .count();
                let restricted = construct
                    .iter()
                    .filter(|b| b.availability == Availability::Restricted && !b.enabled)
                    .count();
                let costed = construct.iter().filter(|b| b.cost > 0).count();
                if available == 0 || restricted == 0 || costed == 0 {
                    Tick::Fail(format!(
                        "dozer bar: {} construct buttons, {available} available, {restricted} \
                         restricted, {costed} with a cost",
                        construct.len()
                    ))
                } else {
                    Tick::Pass(format!(
                        "dozer bar: {} buttons, {} construct ({available} available, \
                         {restricted} restricted by prerequisites, {costed} costed)",
                        bar.buttons.len(),
                        construct.len()
                    ))
                }
            }
            "general's powers" => self.purchase_step(f),
            "power shortcut" => self.shortcut_step(f)?,
            "build power" => self.build_step(f, "FS_POWER")?,
            "build barracks" => self.build_step(f, "FS_BARRACKS")?,
            "build supply center" => self.build_step(f, "FS_SUPPLY_CENTER")?,
            "rally point" => {
                let barracks = self.barracks.expect("built");
                let id = self.id(f, barracks);
                if sub == 0 {
                    select(f, &[id]);
                    self.sub = 1;
                    return Ok(Tick::Wait);
                }
                let p = f.list.objects[barracks].position;
                let pos = [p[0] + 70.0, p[1] - 70.0, p[2]];
                match expect(click(f, at(None, pos)), MSG_SET_RALLY_POINT) {
                    Ok(e) => Tick::Pass(format!("ground click with barracks: {}", e.hint.label())),
                    Err(e) => Tick::Fail(e),
                }
            }
            "barracks queue" => {
                let barracks = self.barracks.expect("built");
                let bar = self.bar(f, barracks);
                let ranger = bar.buttons.iter().find_map(|b| match b.action {
                    Action::Build { template_id, .. }
                        if b.label.contains("Ranger") && b.enabled =>
                    {
                        Some(template_id)
                    }
                    _ => None,
                });
                let upgrade = bar.buttons.iter().find(|b| {
                    matches!(b.action, Action::Upgrade { .. }) && b.label.contains("Capture")
                });
                let (Some(ranger), Some(upgrade)) = (ranger, upgrade) else {
                    return Ok(Tick::Fail(format!(
                        "barracks bar lacks ranger or capture upgrade: {:?}",
                        bar.buttons.iter().map(|b| &b.label).collect::<Vec<_>>()
                    )));
                };
                if !upgrade.enabled {
                    return Ok(Tick::Fail("capture upgrade not enabled".into()));
                }
                let cost = upgrade.cost;
                for k in 0..2 {
                    let mut m = GameMessage::new(MSG_QUEUE_UNIT_CREATE, f.human as i32);
                    m.append_integer_argument(i32::from(ranger));
                    m.append_integer_argument((bar.next_production_id + k) as i32);
                    f.commands.append(m);
                }
                let m = controlbar::button_message(&upgrade.action, bar.object, f.human)
                    .expect("an upgrade message");
                f.commands.append(m);
                Tick::Pass(format!(
                    "2 rangers and the capture upgrade (cost {cost}) queued"
                ))
            }
            "resume construction" => match sub {
                0 => {
                    if self.construct(f, "FS_WARFACTORY")? {
                        self.sub = 1;
                    }
                    Tick::Wait
                }
                1 => {
                    let (plan, _) = self.building.expect("ordered");
                    let site = mine(f).into_iter().find(|&i| {
                        f.list.objects[i].template == plan
                            && !finished(f.list, i)
                            && f.list.objects[i].construction_percent > 15.0
                    });
                    if let Some(site) = site {
                        // The dozer leaves it (`MSG_DO_STOP`).
                        self.factory = Some(site);
                        send(f, MSG_DO_STOP);
                        self.sub = 2;
                        self.since = now;
                    }
                    Tick::Wait
                }
                2 => {
                    let site = self.factory.expect("found");
                    if now < self.since + 45 {
                        self.remembered = f.list.objects[site].construction_percent;
                        return Ok(Tick::Wait);
                    }
                    let id = self.id(f, site);
                    let pos = f.list.objects[site].position;
                    match expect(click(f, at(Some(id), pos)), MSG_RESUME_CONSTRUCTION) {
                        Ok(_) => {
                            self.sub = 3;
                            Tick::Wait
                        }
                        Err(e) => Tick::Fail(e),
                    }
                }
                _ => {
                    let site = self.factory.expect("found");
                    if finished(f.list, site) {
                        Tick::Pass(format!(
                            "stopped at {:.0}%, resumed by a click and finished",
                            self.remembered
                        ))
                    } else {
                        Tick::Wait
                    }
                }
            },
            "dock" => {
                let Some(&chinook) = mine_named(f, "Chinook").first() else {
                    return Ok(Tick::Wait);
                };
                self.chinook = Some(chinook);
                let id = self.id(f, chinook);
                if sub == 0 {
                    select(f, &[id]);
                    self.sub = 1;
                    return Ok(Tick::Wait);
                }
                let from = f.list.objects[chinook].position;
                let mut best: Option<(f32, usize)> = None;
                for &o in &f.list.registered {
                    if !alive(f.list, o) || o == chinook {
                        continue;
                    }
                    if client_action::can_do_action(
                        f.list,
                        f.ctx,
                        chinook,
                        Some(o),
                        client_action::Action::DockAt,
                    )? {
                        let d = flat(from, f.list.objects[o].position);
                        if best.is_none_or(|(bd, _)| d < bd) {
                            best = Some((d, o));
                        }
                    }
                }
                let Some((_, dock)) = best else {
                    return Ok(Tick::Skip("no dock the Chinook can use".into()));
                };
                // With no rappellers aboard its combat drop is greyed out.
                let drop = client::command_buttons(f.list, f.ctx, chinook)
                    .into_iter()
                    .find(|&b| {
                        oxide_hour_data::command::GUI_COMMAND_NAMES
                            [f.ctx.commands.buttons[b].command]
                            == "COMBATDROP"
                    })
                    .map(|b| client_action::command_availability(f.list, f.ctx, chinook, b));
                if drop.is_some_and(|a| a != Availability::Restricted) {
                    return Ok(Tick::Fail(format!(
                        "the empty Chinook's combat drop is {drop:?}"
                    )));
                }
                let target = self.id(f, dock);
                let pos = f.list.objects[dock].position;
                match expect(click(f, at(Some(target), pos)), MSG_DOCK) {
                    Ok(_) => Tick::Pass(format!(
                        "Chinook docks at {}; empty combat drop {}",
                        name(f.ctx, f.list, dock),
                        if drop.is_some() {
                            "restricted"
                        } else {
                            "absent"
                        }
                    )),
                    Err(e) => Tick::Fail(e),
                }
            }
            "force attack" => {
                let rangers = mine_named(f, "Ranger");
                if rangers.len() < 2 {
                    return Ok(Tick::Wait);
                }
                self.rangers = rangers;
                let ranger = self.rangers[0];
                let plant = self.plant.expect("built");
                let plant_id = self.id(f, plant);
                let pos = f.list.objects[plant].position;
                match sub {
                    0 => {
                        let id = self.id(f, ranger);
                        select(f, &[id]);
                        self.sub = 1;
                        Tick::Wait
                    }
                    1 => {
                        // A plain click on one's own plant does nothing.
                        let plain = context::evaluate(
                            f.list,
                            f.ctx,
                            f.human,
                            &at(Some(plant_id), pos),
                            false,
                        )?;
                        if !plain.messages.is_empty() || plain.hint != context::Hint::Nothing {
                            return Ok(Tick::Fail(format!(
                                "a ranger's plain click on its own plant: {}",
                                plain.hint.label()
                            )));
                        }
                        let mut c = at(Some(plant_id), pos);
                        c.force_attack = true;
                        match expect(click(f, c), MSG_DO_FORCE_ATTACK_OBJECT) {
                            Ok(_) => {
                                self.sub = 2;
                                Tick::Wait
                            }
                            Err(e) => Tick::Fail(e),
                        }
                    }
                    _ => {
                        let (h, max) = health(f, plant);
                        if h < max {
                            send(f, MSG_DO_STOP);
                            Tick::Pass(format!("ctrl-click: the plant is down to {h:.0}/{max:.0}"))
                        } else {
                            Tick::Wait
                        }
                    }
                }
            }
            "dozer repair" => {
                let dozer = self.dozer.expect("found");
                let plant = self.plant.expect("built");
                match sub {
                    0 => {
                        let id = self.id(f, dozer);
                        select(f, &[id]);
                        self.sub = 1;
                        Tick::Wait
                    }
                    1 => {
                        self.remembered = health(f, plant).0;
                        let id = self.id(f, plant);
                        let pos = f.list.objects[plant].position;
                        match expect(click(f, at(Some(id), pos)), MSG_DO_REPAIR) {
                            Ok(_) => {
                                self.sub = 2;
                                Tick::Wait
                            }
                            Err(e) => Tick::Fail(e),
                        }
                    }
                    _ => {
                        let (h, _) = health(f, plant);
                        if h > self.remembered {
                            Tick::Pass(format!(
                                "the plant repaired from {:.1} to {h:.1}",
                                self.remembered
                            ))
                        } else {
                            Tick::Wait
                        }
                    }
                }
            }
            "humvee" => {
                let factory = self.factory.expect("built");
                match sub {
                    0 => {
                        let bar = self.bar(f, factory);
                        let humvee = bar.buttons.iter().find_map(|b| match b.action {
                            Action::Build { template_id, .. }
                                if b.label.contains("Humvee") && b.enabled =>
                            {
                                Some(template_id)
                            }
                            _ => None,
                        });
                        let Some(humvee) = humvee else {
                            return Ok(Tick::Fail("no Humvee button enabled".into()));
                        };
                        let id = self.id(f, factory);
                        select(f, &[id]);
                        let mut m = GameMessage::new(MSG_QUEUE_UNIT_CREATE, f.human as i32);
                        m.append_integer_argument(i32::from(humvee));
                        m.append_integer_argument(bar.next_production_id as i32);
                        f.commands.append(m);
                        self.sub = 1;
                        Tick::Wait
                    }
                    _ => match mine_named(f, "Humvee").first() {
                        Some(&h) => {
                            self.humvee = Some(h);
                            Tick::Pass(name(f.ctx, f.list, h))
                        }
                        None => Tick::Wait,
                    },
                }
            }
            "enter transport" | "evacuate button" => {
                let leave_by_evacuate = STEPS[self.step] == "evacuate button";
                let ranger = self.rangers[0];
                let humvee = self.humvee.expect("made");
                match sub {
                    0 => {
                        let id = self.id(f, ranger);
                        select(f, &[id]);
                        self.sub = 1;
                        Tick::Wait
                    }
                    1 => {
                        let id = self.id(f, humvee);
                        let pos = f.list.objects[humvee].position;
                        match expect(click(f, at(Some(id), pos)), MSG_ENTER) {
                            Ok(_) => {
                                self.sub = 2;
                                Tick::Wait
                            }
                            Err(e) => Tick::Fail(e),
                        }
                    }
                    2 => {
                        if f.list.objects[ranger].contained_by != Some(humvee) {
                            return Ok(Tick::Wait);
                        }
                        if !leave_by_evacuate {
                            return Ok(Tick::Pass("the ranger is inside the Humvee".into()));
                        }
                        let id = self.id(f, humvee);
                        select(f, &[id]);
                        self.sub = 3;
                        Tick::Wait
                    }
                    3 => {
                        let bar = self.bar(f, humvee);
                        let Some(b) = bar.buttons.iter().find(|b| b.action == Action::Evacuate)
                        else {
                            return Ok(Tick::Fail("no evacuate button".into()));
                        };
                        if !b.enabled {
                            return Ok(Tick::Fail("evacuate button disabled with a rider".into()));
                        }
                        let m = controlbar::button_message(&b.action, bar.object, f.human)
                            .expect("evacuate");
                        f.commands.append(m);
                        self.sub = 4;
                        Tick::Wait
                    }
                    _ => {
                        if f.list.objects[ranger].contained_by.is_none() {
                            Tick::Pass("re-entered, then evacuated by the button".into())
                        } else {
                            Tick::Wait
                        }
                    }
                }
            }
            "exit button" => {
                let ranger = self.rangers[0];
                let humvee = self.humvee.expect("made");
                match sub {
                    0 => {
                        let id = self.id(f, humvee);
                        select(f, &[id]);
                        self.sub = 1;
                        Tick::Wait
                    }
                    1 => {
                        let bar = self.bar(f, humvee);
                        let rider = self.id(f, ranger);
                        let Some(b) = bar
                            .buttons
                            .iter()
                            .find(|b| b.action == Action::Exit { rider })
                        else {
                            return Ok(Tick::Fail(format!(
                                "no exit button for the rider: {:?}",
                                bar.buttons.iter().map(|b| &b.label).collect::<Vec<_>>()
                            )));
                        };
                        self.lines
                            .push(format!("  exit button labelled {}", b.label));
                        let m = controlbar::button_message(&b.action, bar.object, f.human)
                            .expect("exit");
                        f.commands.append(m);
                        self.sub = 2;
                        Tick::Wait
                    }
                    _ => {
                        if f.list.objects[ranger].contained_by.is_none() {
                            Tick::Pass("the rider's exit button let it out".into())
                        } else {
                            Tick::Wait
                        }
                    }
                }
            }
            "waypoints" => {
                let humvee = self.humvee.expect("made");
                let p = f.list.objects[humvee].position;
                match sub {
                    0 => {
                        let id = self.id(f, humvee);
                        select(f, &[id]);
                        self.sub = 1;
                        Tick::Wait
                    }
                    _ => {
                        let mut kinds = Vec::new();
                        for (dx, dy) in [(90.0, 0.0), (90.0, 90.0)] {
                            let mut c = at(None, [p[0] + dx, p[1] + dy, p[2]]);
                            c.waypoint = true;
                            match expect(click(f, c), MSG_ADD_WAYPOINT) {
                                Ok(e) => kinds.extend(e.kinds),
                                Err(e) => return Ok(Tick::Fail(e)),
                            }
                        }
                        Tick::Pass(format!("Alt-clicks made {kinds:?}"))
                    }
                }
            }
            mode @ ("guard button" | "attack-move button") => {
                let humvee = self.humvee.expect("made");
                let (button_name, kind) = if mode == "guard button" {
                    ("Command_Guard", MSG_DO_GUARD_POSITION)
                } else {
                    ("Command_AttackMove", MSG_DO_ATTACKMOVETO)
                };
                let bar = self.bar(f, humvee);
                let Some((button, availability)) = target_button(f, &bar, button_name) else {
                    return Ok(Tick::Fail(format!("no {button_name} target button")));
                };
                if availability != Availability::Available {
                    return Ok(Tick::Fail(format!("{button_name} is {availability:?}")));
                }
                let p = f.list.objects[humvee].position;
                let mut c = at(None, [p[0] - 60.0, p[1], p[2]]);
                c.command = Some(Pending {
                    button,
                    source: bar.object,
                });
                // A button with a radius cursor lays it under the mouse.
                let cursor_type = f.ctx.commands.buttons[button].radius_cursor;
                let mut cursor_note = String::new();
                if cursor_type != 0 {
                    let templates = crate::radius_cursor::load(&mut self.fs);
                    let decal = crate::radius_cursor::for_pending(
                        f.list,
                        f.ctx,
                        f.human,
                        f.height_map,
                        &templates,
                        c.command.expect("set above"),
                        [c.pos[0], c.pos[1]],
                        |_, _| Some(0),
                    );
                    match decal {
                        Some(d) if !d.vertices.is_empty() => {
                            cursor_note =
                                format!(", radius cursor of {} corners", d.vertices.len());
                        }
                        _ => {
                            return Ok(Tick::Fail(format!(
                                "{button_name}: no radius cursor (type {cursor_type})"
                            )))
                        }
                    }
                }
                match expect(click(f, c), kind) {
                    Ok(e) if e.command_done => Tick::Pass(format!(
                        "{button_name} mode, then a ground click: {}{cursor_note}",
                        e.hint.label()
                    )),
                    Ok(_) => Tick::Fail("the mode did not end".into()),
                    Err(e) => Tick::Fail(e),
                }
            }
            "radar clicks" => {
                // `LeftHUDInput` with a selection: a plain move, an armed
                // attack move, and the attack-move button's mode, which a
                // radar click leaves set.
                let humvee = self.humvee.expect("made");
                let bar = self.bar(f, humvee);
                let Some((button, _)) = target_button(f, &bar, "Command_AttackMove") else {
                    return Ok(Tick::Fail("no Command_AttackMove target button".into()));
                };
                let p = f.list.objects[humvee].position;
                let mut c = at(None, [p[0] - 20.0, p[1], p[2]]);
                c.radar = true;
                if let Err(e) = expect(click(f, c), MSG_DO_MOVETO) {
                    return Ok(Tick::Fail(e));
                }
                c.attack_move = true;
                if let Err(e) = expect(click(f, c), MSG_DO_ATTACKMOVETO) {
                    return Ok(Tick::Fail(e));
                }
                c.attack_move = false;
                c.command = Some(Pending {
                    button,
                    source: bar.object,
                });
                match expect(click(f, c), MSG_DO_ATTACKMOVETO) {
                    Ok(e) if !e.command_done => {
                        Tick::Pass("radar: move, attack move, attack-move mode kept".into())
                    }
                    Ok(_) => Tick::Fail("a radar click ended the mode".into()),
                    Err(e) => Tick::Fail(e),
                }
            }
            "damage humvee" => {
                let ranger = self.rangers[1];
                let humvee = self.humvee.expect("made");
                match sub {
                    0 => {
                        let id = self.id(f, ranger);
                        select(f, &[id]);
                        self.sub = 1;
                        Tick::Wait
                    }
                    1 => {
                        let id = self.id(f, humvee);
                        let mut c = at(Some(id), f.list.objects[humvee].position);
                        c.force_attack = true;
                        match expect(click(f, c), MSG_DO_FORCE_ATTACK_OBJECT) {
                            Ok(_) => {
                                self.sub = 2;
                                Tick::Wait
                            }
                            Err(e) => Tick::Fail(e),
                        }
                    }
                    _ => {
                        let (h, max) = health(f, humvee);
                        if h < max * 0.9 {
                            send(f, MSG_DO_STOP);
                            Tick::Pass(format!("the Humvee is down to {h:.0}/{max:.0}"))
                        } else {
                            Tick::Wait
                        }
                    }
                }
            }
            "get repaired" => {
                let humvee = self.humvee.expect("made");
                let factory = self.factory.expect("built");
                match sub {
                    0 => {
                        let id = self.id(f, humvee);
                        select(f, &[id]);
                        self.sub = 1;
                        Tick::Wait
                    }
                    1 => {
                        self.remembered = health(f, humvee).0;
                        let id = self.id(f, factory);
                        let pos = f.list.objects[factory].position;
                        match expect(click(f, at(Some(id), pos)), MSG_GET_REPAIRED) {
                            Ok(_) => {
                                self.sub = 2;
                                Tick::Wait
                            }
                            Err(e) => Tick::Fail(e),
                        }
                    }
                    _ => {
                        let (h, _) = health(f, humvee);
                        if h > self.remembered {
                            Tick::Pass(format!(
                                "repaired at the war factory from {:.1} to {h:.1}",
                                self.remembered
                            ))
                        } else {
                            Tick::Wait
                        }
                    }
                }
            }
            "hurt ranger" => {
                let (victim, shooter) = (self.rangers[0], self.rangers[1]);
                match sub {
                    0 => {
                        let id = self.id(f, shooter);
                        select(f, &[id]);
                        self.sub = 1;
                        Tick::Wait
                    }
                    1 => {
                        let id = self.id(f, victim);
                        let mut c = at(Some(id), f.list.objects[victim].position);
                        c.force_attack = true;
                        match expect(click(f, c), MSG_DO_FORCE_ATTACK_OBJECT) {
                            Ok(_) => {
                                self.sub = 2;
                                Tick::Wait
                            }
                            Err(e) => Tick::Fail(e),
                        }
                    }
                    _ => {
                        let (h, max) = health(f, victim);
                        if !alive(f.list, victim) {
                            Tick::Fail("the ranger died".into())
                        } else if h < max {
                            send(f, MSG_DO_STOP);
                            Tick::Pass(format!("the ranger is down to {h:.0}/{max:.0}"))
                        } else {
                            Tick::Wait
                        }
                    }
                }
            }
            "get healed" => {
                let ranger = self.rangers[0];
                let barracks = self.barracks.expect("built");
                match sub {
                    0 => {
                        let id = self.id(f, ranger);
                        select(f, &[id]);
                        self.sub = 1;
                        Tick::Wait
                    }
                    1 => {
                        self.remembered = health(f, ranger).0;
                        let id = self.id(f, barracks);
                        let pos = f.list.objects[barracks].position;
                        // A barracks heals through a `HealContain`, which
                        // retail's click enters (`InGameUI.cpp:4331-4343`:
                        // "this is NOT a transport"), so the click is
                        // `MSG_ENTER`. `MSG_GET_HEALED` is what a heal pad
                        // with any other contain gets; no stock one exists,
                        // so the message itself is sent here.
                        let plain =
                            context::evaluate(f.list, f.ctx, f.human, &at(Some(id), pos), false)?;
                        if plain.hint != context::Hint::Enter {
                            return Ok(Tick::Fail(format!(
                                "a hurt ranger's click on the barracks: {}",
                                plain.hint.label()
                            )));
                        }
                        let mut m = GameMessage::new(MSG_GET_HEALED, f.human as i32);
                        m.append_object_id_argument(id);
                        f.commands.append(m);
                        self.sub = 2;
                        Tick::Wait
                    }
                    2 => {
                        if f.list.objects[ranger].contained_by == Some(barracks) {
                            self.sub = 3;
                        }
                        Tick::Wait
                    }
                    _ => {
                        let (h, max) = health(f, ranger);
                        if h == max && f.list.objects[ranger].contained_by.is_none() {
                            Tick::Pass(format!(
                                "MSG_GET_HEALED: in the barracks at {:.0}, out healed at {h:.0}",
                                self.remembered
                            ))
                        } else {
                            Tick::Wait
                        }
                    }
                }
            }
            "force move" => {
                let humvee = self.humvee.expect("made");
                let plant = self.plant.expect("built");
                match sub {
                    0 => {
                        let id = self.id(f, humvee);
                        select(f, &[id]);
                        self.sub = 1;
                        Tick::Wait
                    }
                    _ => {
                        // Force move mode makes a move of a click on an
                        // object a plain click does nothing with.
                        let id = self.id(f, plant);
                        let mut c = at(Some(id), f.list.objects[plant].position);
                        let plain = context::evaluate(f.list, f.ctx, f.human, &c, false)?;
                        if plain.hint != context::Hint::Nothing {
                            return Ok(Tick::Fail(format!(
                                "a Humvee's plain click on the plant: {}",
                                plain.hint.label()
                            )));
                        }
                        c.force_move = true;
                        match expect(click(f, c), MSG_DO_FORCEMOVETO) {
                            Ok(e) => {
                                Tick::Pass(format!("a click on the plant: {}", e.hint.label()))
                            }
                            Err(e) => Tick::Fail(e),
                        }
                    }
                }
            }
            "weapon buttons" => {
                let ranger = self.rangers[1];
                match sub {
                    0 => {
                        let id = self.id(f, ranger);
                        select(f, &[id]);
                        self.sub = 1;
                        Tick::Wait
                    }
                    _ => {
                        let bar = self.bar(f, ranger);
                        let gun = bar
                            .buttons
                            .iter()
                            .find(|b| matches!(b.action, Action::SwitchWeapon { slot: 0 }));
                        let flashbang =
                            set_button(f, ranger, "Command_AmericaRangerSwitchToFlagBangGrenades")
                                .map(|b| {
                                    client_action::command_availability(f.list, f.ctx, ranger, b)
                                });
                        let Some(gun) = gun.filter(|b| b.enabled) else {
                            return Ok(Tick::Fail("no machine gun button enabled".into()));
                        };
                        // The selected ranger's gun is its current weapon:
                        // its button shows on.
                        if gun.availability != Availability::Active {
                            return Ok(Tick::Fail(format!(
                                "the machine gun in use is {:?}",
                                gun.availability
                            )));
                        }
                        if flashbang != Some(Availability::Restricted) {
                            return Ok(Tick::Fail(format!(
                                "the flash-bang button without its upgrade is {flashbang:?}"
                            )));
                        }
                        let m = controlbar::button_message(&gun.action, bar.object, f.human)
                            .expect("switch");
                        f.commands.append(m);
                        Tick::Pass(
                            "machine gun pressed; flash-bang restricted (NEED_UPGRADE)".into(),
                        )
                    }
                }
            }
            "select enemy" => {
                // A click on the computer's object selects it
                // (`newCountEnemies == 1`), its bar shows the portrait and
                // no command, and a right click orders nothing.
                let Some(enemy) = computer_selectable(f) else {
                    return Ok(Tick::Skip("the computer has nothing selectable".into()));
                };
                let enemy_id = self.id(f, enemy);
                let ranger = self.rangers[0];
                let ranger_id = self.id(f, ranger);
                if sub == 0 {
                    select(f, &[ranger_id]);
                    self.sub = 1;
                    return Ok(Tick::Wait);
                }
                if sub == 1 {
                    let current: Vec<(Relation, bool)> = selection(f)
                        .iter()
                        .filter_map(|&id| f.list.find(id))
                        .map(|i| (relation(f, i), candidate(f, i).structure))
                        .collect();
                    let point = select_rules::Click {
                        point: true,
                        prefer: false,
                    };
                    let outcome =
                        select_rules::left_click(&current, &[candidate(f, enemy)], point, false);
                    return Ok(match outcome {
                        select_rules::Outcome::Select {
                            ids,
                            new_group: true,
                        } if ids == [enemy_id] => {
                            select(f, &ids);
                            self.sub = 2;
                            Tick::Wait
                        }
                        other => Tick::Fail(format!(
                            "a click on {}: {other:?}",
                            name(f.ctx, f.list, enemy)
                        )),
                    });
                }
                if selection(f) != [enemy_id] {
                    return Ok(Tick::Fail(format!("the logic selected {:?}", selection(f))));
                }
                let portrait = controlbar::uncontrolled_portrait(
                    f.list,
                    f.ctx,
                    f.human,
                    &[enemy_id],
                    &mut self.images,
                    &mut self.fs,
                );
                if portrait.as_ref().is_none_or(|p| p.image.is_none()) {
                    return Ok(Tick::Fail("no portrait for the enemy".into()));
                }
                let own = controlbar::uncontrolled_portrait(
                    f.list,
                    f.ctx,
                    f.human,
                    &[ranger_id],
                    &mut self.images,
                    &mut self.fs,
                );
                if own.is_some() {
                    return Ok(Tick::Fail(
                        "one's own ranger took the uncontrolled bar".into(),
                    ));
                }
                let ground = f.list.objects[ranger].position;
                let right = context::evaluate(f.list, f.ctx, f.human, &at(None, ground), false)?;
                let on_it =
                    context::evaluate(f.list, f.ctx, f.human, &at(Some(ranger_id), ground), false)?;
                if !right.messages.is_empty() || !on_it.messages.is_empty() {
                    return Ok(Tick::Fail(format!(
                        "a right click with the enemy selected: {} / {}",
                        right.hint.label(),
                        on_it.hint.label()
                    )));
                }
                Tick::Pass(format!(
                    "{} selected, portrait and no buttons, right clicks order nothing",
                    name(f.ctx, f.list, enemy)
                ))
            }
            "drag mixed" => {
                // A box over the rangers, the plant and the enemy keeps the
                // rangers: any of one's own takes the box.
                let mut boxed: Vec<usize> = self.rangers.clone();
                boxed.extend(self.plant);
                boxed.extend(computer_selectable(f));
                boxed.retain(|&i| alive(f.list, i));
                let rangers: Vec<ObjectId> = self
                    .rangers
                    .iter()
                    .filter(|&&i| alive(f.list, i))
                    .map(|&i| self.id(f, i))
                    .collect();
                if sub == 0 {
                    let candidates: Vec<Candidate> =
                        boxed.iter().map(|&i| candidate(f, i)).collect();
                    let drag = select_rules::Click {
                        point: false,
                        prefer: false,
                    };
                    return Ok(
                        match select_rules::left_click(&[], &candidates, drag, false) {
                            select_rules::Outcome::Select {
                                ids,
                                new_group: true,
                            } if ids == rangers => {
                                select(f, &ids);
                                self.sub = 1;
                                Tick::Wait
                            }
                            other => Tick::Fail(format!("the box made {other:?}")),
                        },
                    );
                }
                let got = selection(f);
                if got == rangers {
                    Tick::Pass(format!(
                        "a box over {} objects selected the {} rangers",
                        boxed.len(),
                        rangers.len()
                    ))
                } else {
                    Tick::Fail(format!("the logic selected {got:?}, not {rangers:?}"))
                }
            }
            "capture building" | "garrison" => {
                let garrison = STEPS[self.step] == "garrison";
                let ranger = self.rangers[1];
                let bar = self.bar(f, ranger);
                let capture = target_button(f, &bar, "Command_AmericaRangerCaptureBuilding");
                if !garrison {
                    match capture {
                        Some((_, Availability::Available)) => {}
                        _ => return Ok(Tick::Wait),
                    }
                }
                let structure = kind_bit("STRUCTURE");
                let from = f.list.objects[ranger].position;
                let mut best: Option<(f32, usize)> = None;
                let button = capture.map(|(b, _)| f.ctx.commands.buttons[b].clone());
                for &o in &f.list.registered {
                    if !alive(f.list, o)
                        || owner(f.ctx, f.list, o) == f.human
                        || f.ctx.things.templates[f.list.objects[o].template].kind_of & structure
                            == 0
                    {
                        continue;
                    }
                    let can = if garrison {
                        client_action::can_do_action(
                            f.list,
                            f.ctx,
                            ranger,
                            Some(o),
                            client_action::Action::EnterObject {
                                check_capacity: true,
                            },
                        )?
                    } else {
                        client_action::can_selection_do_special_power(
                            f.list,
                            f.ctx,
                            &[ranger],
                            button.as_ref().expect("available"),
                            Some(o),
                            None,
                            Rule::Any,
                        )?
                    };
                    if can {
                        let d = flat(from, f.list.objects[o].position);
                        if best.is_none_or(|(bd, _)| d < bd) {
                            best = Some((d, o));
                        }
                    }
                }
                let Some((d, target)) = best else {
                    return Ok(Tick::Skip(if garrison {
                        "no garrisonable building known to the human on this map".into()
                    } else {
                        "capture button available, but no capturable building known to the human"
                            .into()
                    }));
                };
                let id = self.id(f, target);
                let mut c = at(Some(id), f.list.objects[target].position);
                let kind = if garrison {
                    MSG_ENTER
                } else {
                    c.command = capture.map(|(button, _)| Pending {
                        button,
                        source: bar.object,
                    });
                    MSG_DO_SPECIAL_POWER_AT_OBJECT
                };
                match expect(click(f, c), kind) {
                    Ok(e) => Tick::Pass(format!(
                        "{} {} at {d:.0}",
                        e.hint.label(),
                        name(f.ctx, f.list, target)
                    )),
                    Err(e) => Tick::Fail(e),
                }
            }
            _ => Tick::Pass(String::new()),
        })
    }

    fn frame(&mut self, f: &mut LiveFrame<'_, '_>) -> io::Result<bool> {
        if STEPS[self.step] == "done" {
            return Ok(false);
        }
        let now = f.ctx.frame;
        let tick = if now > self.since + STEP_TIMEOUT {
            Tick::Fail(format!("timed out (stage {})", self.sub))
        } else {
            self.step(f)?
        };
        let line = |status: &str, text: String| {
            format!("{status} {:<20} frame {now:>5}: {text}", STEPS[self.step])
        };
        let line = match tick {
            Tick::Wait => return Ok(true),
            Tick::Pass(text) => line("PASS", text),
            Tick::Skip(text) => {
                self.skips += 1;
                line("SKIP", text)
            }
            Tick::Fail(text) => {
                self.failures += 1;
                line("FAIL", text)
            }
        };
        eprintln!("{line}");
        self.lines.push(line);
        if self.failures > 0 {
            return Ok(false);
        }
        self.step += 1;
        self.sub = 0;
        self.since = now;
        Ok(true)
    }
}

pub fn context_test(args: ContextTestArgs) -> io::Result<()> {
    let paths = InstallPaths::from_env()?;
    let mut fs = paths.open_file_system()?;
    let images = ImageLoader::new(&mut fs);
    let text = generals::Text::load(&mut fs);
    let options = SkirmishOptions {
        scenario: ScenarioOptions {
            map: args.map,
            seed: args.seed,
            ..ScenarioOptions::default()
        },
        human: Seat {
            faction: "FactionAmerica".into(),
            difficulty: None,
        },
        computer: Seat {
            faction: "FactionAmerica".into(),
            difficulty: Some(0),
        },
    };
    let mut t = Tester {
        fs,
        images,
        step: 0,
        sub: 0,
        since: 0,
        lines: Vec::new(),
        failures: 0,
        skips: 0,
        dozer: None,
        plant: None,
        barracks: None,
        factory: None,
        chinook: None,
        humvee: None,
        rangers: Vec::new(),
        building: None,
        remembered: 0.0,
        text,
        bought: None,
        charge: None,
        fired: None,
    };
    let summary = run_skirmish(&paths, &options, |f| t.frame(f))?;
    let complete = STEPS[t.step] == "done";
    println!(
        "context-test: map {}, {} frames; {} steps passed, {} skipped, {} failed{}",
        summary.map_name,
        summary.frames_run,
        t.lines.iter().filter(|l| l.starts_with("PASS")).count(),
        t.skips,
        t.failures,
        summary
            .stop
            .as_ref()
            .map_or(String::new(), |(frame, e)| format!(
                "; the logic stopped at {frame}: {e}"
            ))
    );
    for line in &t.lines {
        println!("{line}");
    }
    let _ = t.chinook;
    if t.failures > 0 || summary.stop.is_some() || !complete {
        return Err(io::Error::other("context-test failed"));
    }
    Ok(())
}
