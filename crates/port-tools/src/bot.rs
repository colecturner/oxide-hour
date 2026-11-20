//! A scripted player for the human seat of [`crate::headless::run_skirmish`],
//! for soak runs and the MVP acceptance games. It plays only through the
//! `GameMessage`s a client sends: selection, `MSG_DOZER_CONSTRUCT`,
//! `MSG_QUEUE_UNIT_CREATE`, `MSG_DO_ATTACKMOVETO`, `MSG_PURCHASE_SCIENCE`
//! and `MSG_DO_SPECIAL_POWER*`. It reads the logic's state through the
//! read-only `oxide_hour_logic::client` and `client_action` queries, and
//! never changes the logic directly. Like any script, it sees the whole
//! map.
//!
//! It plans by need, every [`THINK_EVERY`] frames:
//! - **Structures**, one at a time from an idle builder. Power comes first
//!   whenever the next structure would leave the player short. The supply
//!   centre goes beside the nearest full supply dock (not the small piles),
//!   then the barracks and war factory. Later come more power, a second
//!   war factory, a second barracks, and a supply centre at the next dock.
//! - **Economy**: harvesters up to a count per faction, and a dozer or
//!   worker spare for building. Units are queued only with money left over
//!   for the structure the plan waits on.
//! - **Army**: each factory keeps one unit queued, the dearest that can
//!   attack and be afforded. Units gather between the bases. An attack
//!   wave leaves once the army is large enough (larger against harder
//!   computers) and keeps attack-moving to the nearest enemy structure
//!   while it lasts. Enemies near the base call the whole army home first.
//! - **General's powers**: each point buys the first science that can be
//!   bought, preferring one that unlocks a power on the shortcut bar.
//!   Every charged shortcut power is fired at a valid enemy target
//!   (structures first, then units), checked with the client's own
//!   `canDoSpecialPower*`.

use crate::headless::LiveFrame;
use oxide_hour_data::command::GUI_COMMAND_NAMES;
use oxide_hour_data::module::ModuleData;
use oxide_hour_data::science::ScienceType;
use oxide_hour_data::thing::KIND_OF_NAMES;
use oxide_hour_logic::client;
use oxide_hour_logic::client_action::{self as act, option_bit};
use oxide_hour_logic::command_list::GameMessage;
use oxide_hour_logic::dispatch::economy::{
    MSG_DOZER_CANCEL_CONSTRUCT, MSG_DOZER_CONSTRUCT, MSG_PURCHASE_SCIENCE, MSG_QUEUE_UNIT_CREATE,
    MSG_QUEUE_UPGRADE,
};
use oxide_hour_logic::dispatch::selection::MSG_CREATE_SELECTED_GROUP;
use oxide_hour_logic::module::{ModuleKind, ModuleState};
use oxide_hour_logic::object::{
    NewObjectContext, ObjectId, ObjectList, INVALID_ID, OBJECT_STATUS_DESTROYED,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use std::collections::HashMap;
use std::io;

// `GameMessage::Type` values private to the dispatcher.
const MSG_DO_SPECIAL_POWER: i32 = 1040;
const MSG_DO_SPECIAL_POWER_AT_LOCATION: i32 = 1041;
const MSG_DO_SPECIAL_POWER_AT_OBJECT: i32 = 1042;
const MSG_DO_ATTACK_OBJECT: i32 = 1059;
const MSG_EVACUATE: i32 = 1054;
const MSG_RESUME_CONSTRUCTION: i32 = 1065;
const MSG_ENTER: i32 = 1066;
const MSG_DOCK: i32 = 1067;
const MSG_DO_ATTACKMOVETO: i32 = 1069;
/// `INVALID_ANGLE`.
const INVALID_ANGLE: f32 = -100.0;

/// The units the army is made of, in turn at each factory that can make
/// them: main battle tanks and anti-tank and anti-infantry soldiers.
const ARMY: &[&str] = &[
    "AmericaTankCrusader",
    "AmericaTankPaladin",
    "AmericaInfantryMissileDefender",
    "AmericaInfantryRanger",
    "ChinaTankBattleMaster",
    "ChinaTankGattling",
    "ChinaInfantryTankHunter",
    "ChinaInfantryRedguard",
    "GLATankScorpion",
    "GLATankMarauder",
    "GLAVehicleQuadCannon",
    "GLAVehicleRocketBuggy",
    "GLAInfantryTunnelDefender",
    "GLAInfantryRebel",
];

/// The player upgrades the bot buys (parts of their names): the capture
/// at once, the others with money to spare.
const UPGRADES: &[&str] = &[
    "CaptureBuilding",
    "Nationalism",
    "ChainGuns",
    "APRockets",
    "APBullets",
    "JunkRepair",
    "CompositeArmor",
    "AdvancedTraining",
    "FlashBang",
    "LaserMissiles",
    "TOWMissile",
];

/// The bot looks at the game this often.
const THINK_EVERY: u32 = 15;
/// A construction order not started by then is given up.
const BUILD_TIMEOUT: u32 = 900;
/// The army is re-ordered this often.
const ARMY_EVERY: u32 = 150;
/// Enemies this near a structure of the bot's bring the army home.
const DEFEND_RADIUS: f32 = 450.0;
/// Units of a wave further ahead of its middle than this wait for it.
const STRAGGLE: f32 = 200.0;
/// Units this near the structure under attack attack it directly.
const ASSAULT_RADIUS: f32 = 300.0;

fn kind_bit(name: &str) -> u128 {
    1 << KIND_OF_NAMES
        .iter()
        .position(|k| *k == name)
        .expect("a KindOf name")
}

/// The bot's fighting units.
fn army(mine: &[Seen]) -> usize {
    let not_army = kind_bit("STRUCTURE") | kind_bit("DOZER") | kind_bit("HARVESTER");
    mine.iter()
        .filter(|o| o.kind & not_army == 0 && o.is("CAN_ATTACK") && !o.is("AIRCRAFT") && !o.slave)
        .count()
}

#[derive(Debug, Default, Clone, Copy)]
pub struct BotStats {
    pub structures_ordered: u32,
    pub units_queued: u32,
    pub attacks: u32,
    pub sciences: u32,
    pub powers_fired: u32,
    pub entered: u32,
}

/// The bot's settings.
#[derive(Debug, Clone, Copy)]
pub struct BotConfig {
    /// The army size that launches an attack wave.
    pub wave: usize,
    /// A wave falls back to gathering below this many units.
    pub regroup: usize,
    /// Construction orders at once.
    pub builders: usize,
    /// Base defences.
    pub defences: usize,
}

impl Default for BotConfig {
    fn default() -> Self {
        Self::for_difficulty(0)
    }
}

impl BotConfig {
    /// Larger waves against harder computers (0 easy, 1 normal, 2 hard).
    pub fn for_difficulty(difficulty: i32) -> Self {
        match difficulty {
            0 => Self {
                wave: 8,
                regroup: 3,
                builders: 2,
                defences: 0,
            },
            1 => Self {
                wave: 24,
                regroup: 6,
                builders: 2,
                defences: 2,
            },
            _ => Self {
                wave: 30,
                regroup: 8,
                builders: 2,
                defences: 3,
            },
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct Bot {
    pub config: BotConfig,
    /// Construction orders under way.
    building: Vec<Order>,
    production_ids: HashMap<ObjectId, u32>,
    enemy_start: Option<[f32; 3]>,
    /// An attack wave is out.
    attacking: bool,
    /// The units of the attack wave.
    wave: Vec<ObjectId>,
    /// Each harvester's dock.
    harvesting: HashMap<ObjectId, ObjectId>,
    /// A builder traced each think (`OXIDE_HOUR_BOT_TRACE=5`).
    watch: Option<ObjectId>,
    /// Each unfinished structure's last progress and its frame.
    progress: HashMap<ObjectId, (f32, u32)>,
    /// The last order of each fighting unit.
    orders: HashMap<ObjectId, Command>,
    /// Tech buildings being captured: the soldier, the frame sent and the
    /// frame of the capture order.
    capturing: HashMap<ObjectId, (ObjectId, u32, u32)>,
    /// Plans that could not be placed, with the frame, to try later.
    unplaceable: HashMap<usize, u32>,
    /// Units use their own abilities too (`OXIDE_HOUR_BOT_ABILITIES`).
    abilities: bool,
    /// Each located power is also sent at its target object first
    /// (`OXIDE_HOUR_BOT_PROBE_AT_OBJECT`), a message retail refuses.
    probe_at_object: bool,
    /// Infantry garrison buildings and ride transports, which empty
    /// now and then (`OXIDE_HOUR_BOT_OCCUPY`).
    occupy: bool,
    /// One superweapon once the base stands (`OXIDE_HOUR_BOT_SUPERWEAPON`).
    superweapon: bool,
    /// Units preferred over the usual army, by the end of their template
    /// names (`OXIDE_HOUR_BOT_ARMY=ChinaTankOverlord,AmericaJetAurora`);
    /// aircraft among them are built too.
    army_extra: Vec<String>,
    /// Structures of these `KindOf`s, one each once a war factory stands
    /// (`OXIDE_HOUR_BOT_STRUCTURES=FS_AIRFIELD,FS_STRATEGY_CENTER`).
    structures_extra: Vec<&'static str>,
    pub stats: BotStats,
}

/// One object as the bot sees it.
#[derive(Debug, Clone)]
struct Seen {
    index: usize,
    slave: bool,
    id: ObjectId,
    template: usize,
    position: [f32; 3],
    kind: u128,
    building: bool,
}

impl Seen {
    fn is(&self, name: &str) -> bool {
        self.kind & kind_bit(name) != 0
    }
}

fn owner(ctx: &NewObjectContext<'_>, list: &ObjectList, index: usize) -> usize {
    let team = &ctx.teams.teams[list.objects[index].team];
    ctx.teams.prototypes[team.prototype].owner
}

fn flat(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// The data of the object's behavior module `module`.
fn module_data<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
    module: usize,
) -> Option<&'a ModuleData> {
    let things = ctx.things;
    let ModuleKind::Behavior(i) = list.objects[object].modules[module].kind else {
        return None;
    };
    let nugget = &things.templates[list.objects[object].template].behavior_modules[i];
    Some(&things.module_data[nugget.data].data)
}

/// An order to fighting units.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Command {
    AttackMove([f32; 3]),
    Attack(ObjectId),
}

/// A construction order.
#[derive(Debug, Clone, Copy)]
struct Order {
    kind: &'static str,
    plan: usize,
    since: u32,
    /// How many of the plan there were, placed or ordered, before.
    count: usize,
    builder: ObjectId,
    site: [f32; 3],
    /// The structure is on the map.
    placed: bool,
}

/// A GLA worker acting as a supply truck.
fn as_truck(list: &ObjectList, object: usize) -> bool {
    list.objects[object].modules.iter().any(|m| match &m.state {
        ModuleState::Ai(a) => a.worker_as_supply_truck,
        _ => false,
    })
}

/// A builder's AI state, for traces.
fn worker_state(list: &ObjectList, object: usize) -> String {
    let o = &list.objects[object];
    let ai = o.modules.iter().rev().find_map(|m| match &m.state {
        ModuleState::Ai(a) => Some(a),
        _ => None,
    });
    match ai {
        Some(a) => format!(
            "at {:.0},{:.0} dozer {:?} as_truck {} truck {:?} machine {:?}",
            o.position[0],
            o.position[1],
            a.dozer
                .as_ref()
                .map(|d| (&d.primary, d.build_task.as_ref().map(|t| t.target))),
            a.worker_as_supply_truck,
            a.supply_truck,
            a.machine.as_ref().map(|m| format!("{:?}", m.state)),
        ),
        None => String::new(),
    }
}

/// A slave (a stinger site's soldier, a drone), which stays by its
/// master.
fn slaved(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    (0..list.objects[object].modules.len()).any(|m| {
        matches!(
            module_data(list, ctx, object, m),
            Some(ModuleData::SlavedUpdate(_))
        )
    })
}

/// What the plan wants built next.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Want {
    /// A structure of this `KindOf`, near this point.
    /// The bool tells a structure the economy needs (money is saved for
    /// it) from one that waits for spare money.
    Structure(&'static str, Option<[f32; 3]>, bool),
    Nothing,
}

impl Bot {
    pub fn new(config: BotConfig) -> Self {
        let on = |name: &str| oxide_hour_core::env::var_os(name).is_some_and(|v| v != "0");
        let list = |name: &str| -> Vec<String> {
            oxide_hour_core::env::var(name)
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect()
        };
        let structures_extra = list("OXIDE_HOUR_BOT_STRUCTURES")
            .into_iter()
            .filter(|k| KIND_OF_NAMES.contains(&k.as_str()))
            .map(|k| &*Box::leak(k.into_boxed_str()))
            .collect();
        Self {
            config,
            abilities: on("OXIDE_HOUR_BOT_ABILITIES"),
            probe_at_object: on("OXIDE_HOUR_BOT_PROBE_AT_OBJECT"),
            occupy: on("OXIDE_HOUR_BOT_OCCUPY"),
            superweapon: on("OXIDE_HOUR_BOT_SUPERWEAPON"),
            army_extra: list("OXIDE_HOUR_BOT_ARMY"),
            structures_extra,
            ..Self::default()
        }
    }

    /// Infantry not in the wave enter the nearest structure or transport
    /// of the bot's (or a neutral one) that takes them, one order a pass;
    /// every 1800 frames each occupied container is emptied.
    fn occupy(&mut self, frame: &mut LiveFrame<'_, '_>, mine: &[Seen]) -> io::Result<()> {
        let now = frame.ctx.frame;
        let player = frame.human;
        if now.is_multiple_of(1800) {
            let (list, _) = (&*frame.list, &*frame.ctx);
            let full: Vec<ObjectId> = mine
                .iter()
                .filter(|o| !act::contained(list, o.index).is_empty())
                .map(|o| o.id)
                .collect();
            for c in full {
                Self::select(frame, &[c]);
                frame
                    .commands
                    .append(GameMessage::new(MSG_EVACUATE, player as i32));
            }
            return Ok(());
        }
        let (list, ctx) = (&*frame.list, &*frame.ctx);
        let Some(centre) = mine
            .iter()
            .find(|o| o.is("COMMANDCENTER"))
            .map(|o| o.position)
        else {
            return Ok(());
        };
        let capturing: Vec<ObjectId> = self.capturing.values().map(|&(u, _, _)| u).collect();
        let riders: Vec<&Seen> = mine
            .iter()
            .filter(|o| o.is("INFANTRY") && !o.slave)
            .filter(|o| !self.wave.contains(&o.id) && !capturing.contains(&o.id))
            .collect();
        // Own transports and structures, and neutral buildings near home.
        let containers: Vec<(usize, ObjectId, [f32; 3])> = list
            .registered
            .iter()
            .copied()
            .filter(|&i| {
                let o = &list.objects[i];
                let who = owner(ctx, list, i);
                !o.effectively_dead
                    && o.status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0
                    && (who == player || (who == 0 && flat(o.position, centre) < 900.0))
            })
            .map(|i| (i, list.objects[i].id, list.objects[i].position))
            .collect();
        for r in riders {
            let mut best: Option<(f32, ObjectId)> = None;
            for &(i, id, at) in &containers {
                if i == r.index {
                    continue;
                }
                let d = flat(at, r.position);
                if best.is_some_and(|(b, _)| b <= d) || d > 900.0 {
                    continue;
                }
                // A container the port cannot enter yet (a mob nexus, a
                // parachute) is passed over.
                if act::can_do_action(
                    list,
                    ctx,
                    r.index,
                    Some(i),
                    act::Action::EnterObject {
                        check_capacity: true,
                    },
                )
                .unwrap_or(false)
                {
                    best = Some((d, id));
                }
            }
            if let Some((_, goal)) = best {
                Self::select(frame, &[r.id]);
                let mut m = GameMessage::new(MSG_ENTER, player as i32);
                m.append_object_id_argument(r.id);
                m.append_object_id_argument(goal);
                frame.commands.append(m);
                self.stats.entered += 1;
                return Ok(());
            }
        }
        Ok(())
    }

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
                    slave: slaved(list, ctx, i),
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
                .find(|o| o.is("COMMANDCENTER"))
                .or(enemy.first())
                .map(|o| o.position);
        }
        // A construction order in frame 0 places the structure but its
        // dozer never builds it (see the forkAT5 note), so the bot waits a
        // second; `OXIDE_HOUR_BOT_START=0` reproduces that.
        let start = oxide_hour_core::env::var("OXIDE_HOUR_BOT_START")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(30);
        if let Some(w) = self.watch {
            if let Some(i) = frame.list.find(w) {
                eprintln!(
                    "bot: frame {now} watch {w:?} {}",
                    worker_state(frame.list, i)
                );
            }
        }
        if !now.is_multiple_of(THINK_EVERY) || now < start {
            return Ok(());
        }
        let mine = Self::objects(frame.list, frame.ctx, frame.human);
        self.upgrades(frame, &mine);
        let want = self.construct(frame, &mine, now)?;
        self.produce(frame, &mine, want);
        if now.is_multiple_of(ARMY_EVERY) {
            self.army(frame, &mine);
        }
        if now.is_multiple_of(300) {
            self.harvest(frame, &mine);
        }
        if now.is_multiple_of(150) {
            self.resume(frame, &mine);
        }
        if now.is_multiple_of(90) {
            self.capture(frame, &mine);
            self.generals(frame, &mine)?;
            if self.occupy {
                self.occupy(frame, &mine)?;
            }
        }
        if oxide_hour_core::env::var_os("OXIDE_HOUR_BOT_TRACE").is_some() && now.is_multiple_of(900)
        {
            let p = &frame.ctx.players.players[frame.human];
            let count = |objects: &[Seen]| {
                let mut counts: HashMap<String, usize> = HashMap::new();
                for o in objects {
                    let name = &frame.ctx.things.templates[o.template].name;
                    *counts
                        .entry(String::from_utf8_lossy(name).into_owned())
                        .or_default() += 1;
                }
                let mut counts: Vec<_> = counts.into_iter().collect();
                counts.sort();
                counts
            };
            let counts = count(&mine);
            if now == 9000 {
                let centres: Vec<String> = mine
                    .iter()
                    .filter(|o| o.is("FS_SUPPLY_CENTER"))
                    .map(|o| format!("{:.0},{:.0}", o.position[0], o.position[1]))
                    .collect();
                let docks = Self::docks(frame, &mine, [0.0; 3]);
                eprintln!("bot: supply centres {centres:?} docks {docks:?}");
            }
            let enemy = count(&Self::objects(frame.list, frame.ctx, frame.computer));
            eprintln!(
                "bot: frame {now} money {} earned {} vs {} power {}/{} rank {} want {want:?} attacking {} \
                 enemy objects {} mine {counts:?} enemy {enemy:?} powers {}",
                p.money, p.money_earned, frame.ctx.players.players[frame.computer].money_earned,
                p.energy_production,
                p.energy_consumption,
                p.rank_level,
                self.attacking,
                Self::objects(frame.list, frame.ctx, frame.computer).len(),
                self.stats.powers_fired,
            );
        }
        Ok(())
    }

    /// The structure `kind` the faction can build, from any builder's
    /// buttons: its template and cost.
    fn plan_for(
        frame: &mut LiveFrame<'_, '_>,
        builders: &[&Seen],
        kind: &str,
    ) -> Option<(usize, i32)> {
        let (list, ctx) = (&*frame.list, &mut *frame.ctx);
        let player = frame.human;
        for builder in builders {
            for b in client::command_buttons(list, ctx, builder.index) {
                let button = &ctx.commands.buttons[b];
                if GUI_COMMAND_NAMES[button.command] != "DOZER_CONSTRUCT" {
                    continue;
                }
                let Some(thing) = button.thing_template else {
                    continue;
                };
                if ctx.things.templates[thing].kind_of & kind_bit(kind) == 0 {
                    continue;
                }
                if !client::is_possible_to_make_unit(list, ctx, builder.index, thing) {
                    continue;
                }
                return Some((thing, client::cost_to_build(ctx, player, thing)));
            }
        }
        None
    }

    /// The supply sources with boxes left away from the enemy's
    /// structures: full docks nearest `from` first, then the small piles.
    /// Each with whether one of `mine`'s supply centres serves it.
    fn docks(
        frame: &LiveFrame<'_, '_>,
        mine: &[Seen],
        from: [f32; 3],
    ) -> Vec<([f32; 3], bool, ObjectId)> {
        let (list, ctx) = (&*frame.list, &*frame.ctx);
        let enemy = Self::objects(list, ctx, frame.computer);
        let mut docks: Vec<([f32; 3], bool, bool, ObjectId)> = list
            .registered
            .iter()
            .map(|&i| &list.objects[i])
            .filter(|o| {
                let t = &ctx.things.templates[o.template];
                t.kind_of & kind_bit("SUPPLY_SOURCE") != 0 && !o.effectively_dead
            })
            .filter(|o| {
                o.modules.iter().any(|m| {
                    matches!(&m.state, ModuleState::Dock(d) if d.is_warehouse && d.boxes_stored > 0)
                })
            })
            .filter(|o| {
                !enemy
                    .iter()
                    .any(|e| e.is("STRUCTURE") && flat(e.position, o.position) < 500.0)
            })
            .map(|o| {
                let small = String::from_utf8_lossy(&ctx.things.templates[o.template].name)
                    .contains("Small");
                let served = mine
                    .iter()
                    .any(|s| s.is("FS_SUPPLY_CENTER") && flat(s.position, o.position) < 350.0);
                (o.position, small, served, o.id)
            })
            .collect();
        docks.sort_by(|a, b| {
            a.1.cmp(&b.1)
                .then(flat(a.0, from).total_cmp(&flat(b.0, from)))
        });
        docks
            .into_iter()
            .map(|(p, _, served, id)| (p, served, id))
            .collect()
    }

    /// What to build next, by need.
    fn want(&self, frame: &mut LiveFrame<'_, '_>, mine: &[Seen], builders: &[&Seen]) -> Want {
        let now = frame.ctx.frame;
        // Placed or ordered.
        let finished = |kind: &str| {
            mine.iter().filter(|o| o.is(kind)).count()
                + self
                    .building
                    .iter()
                    .filter(|b| b.kind == kind && !b.placed)
                    .count()
        };
        let centre = mine
            .iter()
            .find(|o| o.is("COMMANDCENTER"))
            .map(|o| o.position);
        let Some(centre) = centre else {
            return Want::Nothing;
        };
        let p = &frame.ctx.players.players[frame.human];
        let ordered_power: i32 = self
            .building
            .iter()
            .filter(|b| !b.placed)
            .map(|b| frame.ctx.things.templates[b.plan].energy_production)
            .sum();
        let margin = p.energy_production - p.energy_consumption + ordered_power;
        let has_power = Self::plan_for(frame, builders, "FS_POWER").is_some();
        let low_power = |need: i32| has_power && margin < need;
        let unplaceable = &self.unplaceable;
        let blocked = |frame: &mut LiveFrame<'_, '_>, kind: &str| {
            Self::plan_for(frame, builders, kind)
                .is_some_and(|(plan, _)| unplaceable.get(&plan).is_some_and(|&t| now < t + 1800))
        };
        let consumes = |frame: &mut LiveFrame<'_, '_>, kind: &str| {
            Self::plan_for(frame, builders, kind)
                .map_or(0, |(plan, _)| {
                    -frame.ctx.things.templates[plan].energy_production
                })
                .max(0)
        };
        if low_power(1) {
            return Want::Structure("FS_POWER", None, true);
        }
        let docks = Self::docks(frame, mine, centre);
        let served = docks.iter().filter(|d| d.1).count();
        let unserved = docks.iter().find(|d| !d.1).map(|d| d.0);
        // Supply centres ordered and not yet placed.
        let ordered = self
            .building
            .iter()
            .any(|b| b.kind == "FS_SUPPLY_CENTER" && !b.placed);
        let mut order: Vec<(&'static str, Option<[f32; 3]>, bool)> = Vec::new();
        if served == 0 && !ordered && unserved.is_some() {
            order.push(("FS_SUPPLY_CENTER", unserved, true));
        }
        if finished("FS_BARRACKS") == 0 {
            order.push(("FS_BARRACKS", None, true));
        }
        if finished("FS_WARFACTORY") == 0 {
            order.push(("FS_WARFACTORY", None, true));
        }
        if served == 1 && !ordered && unserved.is_some() && now > 3000 {
            order.push(("FS_SUPPLY_CENTER", unserved, true));
        }
        if finished("FS_WARFACTORY") < 2 && now > 4500 {
            order.push(("FS_WARFACTORY", None, false));
        }
        if finished("FS_BARRACKS") < 2 && now > 9000 {
            order.push(("FS_BARRACKS", None, false));
        }
        // Base defences towards the enemy.
        let front = self.enemy_start.map(|e| {
            let d = flat(e, centre).max(1.0);
            [
                centre[0] + (e[0] - centre[0]) / d * 260.0,
                centre[1] + (e[1] - centre[1]) / d * 260.0,
                centre[2],
            ]
        });
        if finished("FS_BASE_DEFENSE") < self.config.defences && finished("FS_WARFACTORY") > 0 {
            order.push(("FS_BASE_DEFENSE", front, false));
        }
        if finished("FS_WARFACTORY") < 3 && now > 13500 {
            order.push(("FS_WARFACTORY", None, false));
        }
        if self.superweapon
            && finished("FS_SUPERWEAPON") == 0
            && finished("FS_WARFACTORY") > 0
            && now > 6000
        {
            order.push(("FS_SUPERWEAPON", None, true));
        }
        if finished("FS_WARFACTORY") > 0 && now > 6000 {
            for &kind in &self.structures_extra {
                if finished(kind) == 0 {
                    order.push((kind, None, false));
                }
            }
        }
        // Money piling up: more factories.
        let money = frame.ctx.players.players[frame.human].money;
        if money > 4000 && finished("FS_WARFACTORY") < 4 {
            order.push(("FS_WARFACTORY", None, false));
        }
        if money > 4000 && finished("FS_BARRACKS") < 3 {
            order.push(("FS_BARRACKS", None, false));
        }
        for (kind, near, core) in order {
            if blocked(frame, kind) || Self::plan_for(frame, builders, kind).is_none() {
                continue;
            }
            if low_power(consumes(frame, kind) + 1) {
                return Want::Structure("FS_POWER", None, true);
            }
            return Want::Structure(kind, near, core);
        }
        // Spare power ahead of the factories' needs.
        if low_power(4) {
            return Want::Structure("FS_POWER", None, false);
        }
        Want::Nothing
    }

    fn construct(
        &mut self,
        frame: &mut LiveFrame<'_, '_>,
        mine: &[Seen],
        now: u32,
    ) -> io::Result<Want> {
        // Orders done, under way or given up.
        let mut given_up = Vec::new();
        self.building.retain_mut(|b| {
            let placed = mine.iter().filter(|o| o.template == b.plan).count();
            if placed > b.count {
                b.placed = true;
            }
            let unfinished = mine.iter().any(|o| o.template == b.plan && o.building);
            let builder_alive = mine.iter().any(|o| o.id == b.builder);
            if b.placed && (!unfinished || !builder_alive) {
                false
            } else if !b.placed && (now > b.since + BUILD_TIMEOUT || !builder_alive) {
                // Never started (blocked site, no money): try again later.
                given_up.push(b.plan);
                false
            } else {
                true
            }
        });
        for plan in given_up {
            self.unplaceable.insert(plan, now);
        }
        let builders: Vec<&Seen> = mine
            .iter()
            .filter(|o| {
                o.is("DOZER") && !o.building && !self.building.iter().any(|b| b.builder == o.id)
            })
            .collect();
        let want = self.want(frame, mine, &builders);
        if self.building.len() >= self.config.builders {
            return Ok(want);
        }
        let Want::Structure(kind, near, _) = want else {
            return Ok(want);
        };
        let Some((plan, cost)) = Self::plan_for(frame, &builders, kind) else {
            return Ok(want);
        };
        let player = frame.human;
        let committed: i64 = self
            .building
            .iter()
            .filter(|b| !b.placed)
            .map(|b| i64::from(client::cost_to_build(frame.ctx, player, b.plan)))
            .sum();
        if i64::from(frame.ctx.players.players[player].money) - committed < i64::from(cost) {
            return Ok(want);
        }
        let centre = mine
            .iter()
            .find(|o| o.is("COMMANDCENTER"))
            .map_or(builders.first().map_or([0.0; 3], |b| b.position), |o| {
                o.position
            });
        let around = near.unwrap_or(centre);
        // A builder that is not carrying supplies, nearest the site (a GLA
        // worker is both).
        // A GLA worker carrying supplies keeps them and never builds (see
        // the forkAT11 note), so one that is not is preferred.
        let list = &*frame.list;
        let Some(builder) = builders.iter().min_by(|a, b| {
            (
                as_truck(list, a.index),
                a.is("HARVESTER"),
                flat(a.position, around),
            )
                .partial_cmp(&(
                    as_truck(list, b.index),
                    b.is("HARVESTER"),
                    flat(b.position, around),
                ))
                .unwrap_or(std::cmp::Ordering::Equal)
        }) else {
            return Ok(want);
        };
        let (list, ctx) = (&*frame.list, &mut *frame.ctx);
        let angle = ctx.things.templates[plan].placement_view_angle;
        let mut site = None;
        // Near a dock or the front: the legal site nearest the point, on
        // the side towards the base. Else rings round the command centre.
        let (first, step, rings) = if near.is_some() {
            (60.0, 25.0, 12)
        } else {
            (110.0, 35.0, 10)
        };
        let mut best: Option<(f32, [f32; 3])> = None;
        'rings: for ring in 0..rings {
            let r = first + ring as f32 * step;
            for k in 0..16 {
                let a = (k as f32 + ring as f32 * 0.5) / 16.0 * std::f32::consts::TAU;
                let (x, y) = (around[0] + r * a.cos(), around[1] + r * a.sin());
                let z = ctx
                    .terrain
                    .and_then(|t| t.surface_height(x, y).ok())
                    .unwrap_or(around[2]);
                let pos = [x, y, z];
                // Not on another order's site.
                if self.building.iter().any(|b| flat(b.site, pos) < 90.0) {
                    continue;
                }
                if client::is_placement_legal(list, ctx, pos, plan, angle, builder.index)? {
                    if near.is_none() {
                        site = Some(pos);
                        break 'rings;
                    }
                    let d = flat(pos, centre);
                    if best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, pos));
                    }
                }
            }
            if best.is_some() {
                break;
            }
        }
        let site = site.or(best.map(|(_, p)| p));
        let Some(pos) = site else {
            self.unplaceable.insert(plan, now);
            return Ok(want);
        };
        let template_id = ctx.things.templates[plan].template_id;
        let count = mine.iter().filter(|o| o.template == plan).count()
            + self.building.iter().filter(|b| b.plan == plan).count();
        let builder_id = builder.id;
        Self::select(frame, &[builder_id]);
        let mut m = GameMessage::new(MSG_DOZER_CONSTRUCT, player as i32);
        m.append_integer_argument(i32::from(template_id));
        m.append_location_argument(pos);
        m.append_real_argument(angle);
        frame.commands.append(m);
        if oxide_hour_core::env::var("OXIDE_HOUR_BOT_TRACE").is_ok_and(|v| v == "5") {
            eprintln!(
                "bot: frame {now} construct {kind} at {:.0},{:.0} by {builder_id:?} {}",
                pos[0],
                pos[1],
                worker_state(frame.list, builder.index)
            );
            self.watch = Some(builder_id);
        }
        self.building.push(Order {
            kind,
            plan,
            since: now,
            count,
            builder: builder_id,
            site: pos,
            placed: false,
        });
        self.stats.structures_ordered += 1;
        Ok(want)
    }

    /// Harvesters and builders wanted: (harvesters, builders).
    fn workforce(frame: &LiveFrame<'_, '_>, mine: &[Seen]) -> (usize, usize, usize) {
        let centre = mine
            .iter()
            .find(|o| o.is("COMMANDCENTER"))
            .map_or([0.0; 3], |o| o.position);
        let supply = Self::docks(frame, mine, centre)
            .iter()
            .filter(|d| d.1)
            .count()
            .min(
                mine.iter()
                    .filter(|o| o.is("FS_SUPPLY_CENTER") && !o.building)
                    .count(),
            );
        // Harvesters, dozers and workers (a GLA worker both builds and
        // harvests, and carries less).
        (supply * 4, 2, supply * 7 + 1)
    }

    /// Queues one unit a think at an idle factory: harvesters and
    /// builders first, then the dearest fighter that leaves money for the
    /// planned structure.
    fn produce(&mut self, frame: &mut LiveFrame<'_, '_>, mine: &[Seen], want: Want) {
        let reserve = match want {
            // Spare money goes to the army until it can hold the base.
            Want::Structure(kind, _, core) if core || army(mine) >= self.config.wave / 2 => {
                let builders: Vec<&Seen> = mine.iter().filter(|o| o.is("DOZER")).collect();
                Self::plan_for(frame, &builders, kind).map_or(0, |(_, cost)| i64::from(cost))
            }
            _ => 0,
        };
        let harvesters = mine.iter().filter(|o| o.is("HARVESTER")).count();
        let dozers = mine
            .iter()
            .filter(|o| o.is("DOZER") && !o.is("HARVESTER"))
            .count();
        let workers = mine
            .iter()
            .filter(|o| o.is("DOZER") && o.is("HARVESTER"))
            .count();
        let (want_harvesters, want_builders, want_workers) = Self::workforce(frame, mine);
        let skip = kind_bit("DOZER") | kind_bit("HARVESTER");
        let producers = mine
            .iter()
            .filter(|o| !o.building && (o.is("STRUCTURE")))
            .cloned()
            .collect::<Vec<_>>();
        let player = frame.human;
        let money = i64::from(frame.ctx.players.players[player].money);
        // Each idle factory's pick: (factory, next production id, unit,
        // cost, economy, infantry).
        let mut picks: Vec<(ObjectId, u32, usize, i32, bool, bool)> = Vec::new();
        for factory in producers {
            let (list, ctx) = (&*frame.list, &mut *frame.ctx);
            let Some(production) =
                oxide_hour_logic::production::production(list, ctx, factory.index)
            else {
                continue;
            };
            if !production.queue.is_empty() {
                continue;
            }
            let next = production.unique_id;
            let mut options: Vec<(usize, i32, u128)> = Vec::new();
            for b in client::command_buttons(list, ctx, factory.index) {
                let button = &ctx.commands.buttons[b];
                if GUI_COMMAND_NAMES[button.command] != "UNIT_BUILD" {
                    continue;
                }
                let Some(thing) = button.thing_template else {
                    continue;
                };
                if !client::is_possible_to_make_unit(list, ctx, factory.index, thing) {
                    continue;
                }
                let cost = client::cost_to_build(ctx, player, thing);
                options.push((thing, cost, ctx.things.templates[thing].kind_of));
            }
            let economy = options.iter().find(|&&(_, cost, kind)| {
                let is = |n: &str| kind & kind_bit(n) != 0;
                let need = if is("HARVESTER") && is("DOZER") {
                    workers < want_workers
                } else if is("HARVESTER") {
                    harvesters < want_harvesters
                } else if is("DOZER") {
                    dozers + workers.min(1) < want_builders
                } else {
                    false
                };
                need && money >= i64::from(cost)
            });
            if let Some(&(thing, cost, _)) = economy {
                picks.push((factory.id, next, thing, cost, true, false));
                continue;
            }
            // The army's units in turn; else the dearest fighter up to 1000.
            let named = |thing: usize| {
                let name = &ctx.things.templates[thing].name;
                ARMY.iter().position(|n| n.as_bytes() == name.as_slice())
            };
            let count = |thing: usize| mine.iter().filter(|o| o.template == thing).count();
            let fighters = options.iter().filter(|&&(_, cost, kind)| {
                kind & skip == 0
                    && kind & kind_bit("DRONE") == 0
                    && kind & kind_bit("AIRCRAFT") == 0
                    && kind & kind_bit("CAN_ATTACK") != 0
                    && cost <= 1000
            });
            let extra = |thing: usize| {
                let name = &ctx.things.templates[thing].name;
                self.army_extra
                    .iter()
                    .position(|n| name.ends_with(n.as_bytes()))
            };
            let pick = if options.iter().any(|&(t, _, _)| extra(t).is_some()) {
                options
                    .iter()
                    .filter(|&&(t, _, _)| extra(t).is_some())
                    .min_by_key(|&&(t, _, _)| (count(t), extra(t)))
            } else if options.iter().any(|&(t, _, _)| named(t).is_some()) {
                options
                    .iter()
                    .filter(|&&(t, _, _)| named(t).is_some())
                    .min_by_key(|&&(t, _, _)| (count(t), named(t)))
            } else {
                fighters.max_by_key(|&&(_, cost, _)| cost)
            };
            if let Some(&(thing, cost, kind)) = pick {
                let infantry = kind & kind_bit("INFANTRY") != 0;
                picks.push((factory.id, next, thing, cost, false, infantry));
            }
        }
        // Economy first, then the dearest fighter. Money is saved for a
        // vehicle rather than spent on soldiers once there are enough of
        // them.
        let soldiers = mine
            .iter()
            .filter(|o| o.is("INFANTRY") && o.is("CAN_ATTACK") && !o.slave)
            .count();
        let vehicles = mine
            .iter()
            .filter(|o| o.is("VEHICLE") && o.is("CAN_ATTACK") && o.kind & skip == 0)
            .count();
        picks.sort_by_key(|p| (!p.4, -p.3));
        let mut chosen = None;
        for p in &picks {
            let affordable = money - i64::from(p.3) >= if p.4 { 0 } else { reserve };
            if affordable {
                chosen = Some(*p);
                break;
            }
            if !p.4 && !p.5 && soldiers >= vehicles * 2 + 4 {
                // Save for this vehicle.
                break;
            }
        }
        let Some((factory, next, unit, _, _, _)) = chosen else {
            return;
        };
        let template_id = frame.ctx.things.templates[unit].template_id;
        let counter = self.production_ids.entry(factory).or_insert(0);
        let id = (*counter).max(next);
        *counter = id.wrapping_add(1);
        Self::select(frame, &[factory]);
        let mut m = GameMessage::new(MSG_QUEUE_UNIT_CREATE, player as i32);
        m.append_integer_argument(i32::from(template_id));
        m.append_integer_argument(id as i32);
        frame.commands.append(m);
        self.stats.units_queued += 1;
    }

    /// Gathers, defends and attacks.
    fn army(&mut self, frame: &mut LiveFrame<'_, '_>, mine: &[Seen]) {
        let not_army = kind_bit("STRUCTURE") | kind_bit("DOZER") | kind_bit("HARVESTER");
        let army: Vec<&Seen> = mine
            .iter()
            .filter(|o| {
                o.kind & not_army == 0
                    && o.is("SELECTABLE")
                    && o.is("CAN_ATTACK")
                    // Aircraft fly with the waves only when asked for.
                    && (!o.is("AIRCRAFT") || !self.army_extra.is_empty())
                    && !o.is("DRONE")
                    && !o.slave
                    && !self.capturing.values().any(|c| c.0 == o.id)
            })
            .collect();
        self.wave.retain(|id| army.iter().any(|o| o.id == *id));
        self.orders.retain(|id, _| army.iter().any(|o| o.id == *id));
        if army.is_empty() {
            self.attacking = false;
            return;
        }
        let enemy = Self::objects(frame.list, frame.ctx, frame.computer);
        let structures: Vec<&Seen> = mine.iter().filter(|o| o.is("STRUCTURE")).collect();
        // Enemy fighters near home, nearest first.
        let mut threats: Vec<(f32, [f32; 3])> = enemy
            .iter()
            .filter(|e| !e.is("STRUCTURE") && e.is("CAN_ATTACK"))
            .filter_map(|e| {
                let d = structures
                    .iter()
                    .map(|s| flat(s.position, e.position))
                    .fold(f32::MAX, f32::min);
                (d < DEFEND_RADIUS).then_some((d, e.position))
            })
            .collect();
        threats.sort_by(|a, b| a.0.total_cmp(&b.0));
        let centre = mine
            .iter()
            .find(|o| o.is("COMMANDCENTER"))
            .or(structures.first().copied())
            .map_or(army[0].position, |o| o.position);
        let enemy_home = self.enemy_start.unwrap_or(centre);
        // A big raid calls the wave home.
        if self.attacking && (self.wave.len() < self.config.regroup || threats.len() >= 6) {
            self.attacking = false;
            self.wave.clear();
        }
        let home: Vec<&Seen> = army
            .iter()
            .copied()
            .filter(|o| !self.wave.contains(&o.id))
            .collect();
        if !self.attacking && threats.is_empty() && home.len() >= self.config.wave {
            self.attacking = true;
            self.wave = home.iter().map(|o| o.id).collect();
        }
        let wave: Vec<&Seen> = army
            .iter()
            .copied()
            .filter(|o| self.wave.contains(&o.id))
            .collect();
        let home: Vec<&Seen> = army
            .iter()
            .copied()
            .filter(|o| !self.wave.contains(&o.id))
            .collect();
        let rally = {
            // A fifth of the way towards the enemy.
            let t = 0.2;
            let p = [
                centre[0] + (enemy_home[0] - centre[0]) * t,
                centre[1] + (enemy_home[1] - centre[1]) * t,
                centre[2],
            ];
            let z = frame
                .ctx
                .terrain
                .and_then(|t| t.surface_height(p[0], p[1]).ok())
                .unwrap_or(p[2]);
            [p[0], p[1], z]
        };
        let ids = |units: &[&Seen]| units.iter().map(|o| o.id).collect::<Vec<_>>();
        // The home guard defends, else gathers.
        let guard_target = threats.first().map_or(rally, |t| t.1);
        self.command(frame, &ids(&home), Command::AttackMove(guard_target));
        if wave.is_empty() {
            return;
        }
        let n = wave.len() as f32;
        let mid = [
            wave.iter().map(|o| o.position[0]).sum::<f32>() / n,
            wave.iter().map(|o| o.position[1]).sum::<f32>() / n,
            wave.iter().map(|o| o.position[2]).sum::<f32>() / n,
        ];
        // The nearest structure that counts, else any enemy.
        let victim = enemy
            .iter()
            .filter(|o| o.is("STRUCTURE"))
            .min_by(|a, b| flat(a.position, mid).total_cmp(&flat(b.position, mid)))
            .or_else(|| {
                enemy
                    .iter()
                    .min_by(|a, b| flat(a.position, mid).total_cmp(&flat(b.position, mid)))
            });
        let target = victim.map_or(enemy_home, |o| o.position);
        // Enemy fighters about the wave are fought first.
        let fight = enemy.iter().any(|e| {
            !e.is("STRUCTURE")
                && e.is("CAN_ATTACK")
                && wave.iter().any(|o| flat(o.position, e.position) < 350.0)
        });
        let assault = victim
            .filter(|o| o.is("STRUCTURE") && !fight)
            .map(|o| (o.id, o.position));
        if oxide_hour_core::env::var_os("OXIDE_HOUR_BOT_TRACE").is_some()
            && frame.ctx.frame.is_multiple_of(900)
        {
            eprintln!(
                "bot: wave {} at {:.0},{:.0} target {:.0},{:.0} home {} threats {}",
                wave.len(),
                mid[0],
                mid[1],
                target[0],
                target[1],
                home.len(),
                threats.len()
            );
        }
        // Attack-move does not take on structures that are no threat: the
        // units already at the target structure are told to attack it.
        let close =
            |o: &&Seen| assault.is_some_and(|(_, at)| flat(o.position, at) < ASSAULT_RADIUS);
        // Out of a fight, units well ahead of the wave wait for it.
        let ahead = |o: &&Seen| {
            !fight && !close(o) && flat(o.position, target) < flat(mid, target) - STRAGGLE
        };
        let near: Vec<ObjectId> = wave.iter().filter(|o| close(o)).map(|o| o.id).collect();
        let waiting: Vec<ObjectId> = wave.iter().filter(|o| ahead(o)).map(|o| o.id).collect();
        let far: Vec<ObjectId> = wave
            .iter()
            .filter(|o| !close(o) && !ahead(o))
            .map(|o| o.id)
            .collect();
        self.command(frame, &waiting, Command::AttackMove(mid));
        if let Some((victim, _)) = assault {
            self.command(frame, &near, Command::Attack(victim));
        }
        self.command(frame, &far, Command::AttackMove(target));
        self.stats.attacks += 1;
    }

    /// Orders the units not already under the same order: a repeated
    /// order would make them drop the targets they are fighting.
    fn command(&mut self, frame: &mut LiveFrame<'_, '_>, units: &[ObjectId], command: Command) {
        // Points within a cell count as the same.
        let key = match command {
            Command::AttackMove(p) => Command::AttackMove([
                (p[0] / 100.0).round() * 100.0,
                (p[1] / 100.0).round() * 100.0,
                0.0,
            ]),
            c => c,
        };
        let fresh: Vec<ObjectId> = units
            .iter()
            .copied()
            .filter(|id| self.orders.get(id) != Some(&key))
            .collect();
        if fresh.is_empty() {
            return;
        }
        for &id in &fresh {
            self.orders.insert(id, key);
        }
        Self::select(frame, &fresh);
        let m = match command {
            Command::AttackMove(p) => {
                let mut m = GameMessage::new(MSG_DO_ATTACKMOVETO, frame.human as i32);
                m.append_location_argument(p);
                m
            }
            Command::Attack(target) => {
                let mut m = GameMessage::new(MSG_DO_ATTACK_OBJECT, frame.human as i32);
                m.append_object_id_argument(target);
                m
            }
        };
        frame.commands.append(m);
    }

    /// Sends an idle builder to each structure left unfinished (its
    /// builder killed or called away).
    fn resume(&mut self, frame: &mut LiveFrame<'_, '_>, mine: &[Seen]) {
        let now = frame.ctx.frame;
        let busy: Vec<ObjectId> = self.building.iter().map(|b| b.builder).collect();
        let mut orders = Vec::new();
        let mut cancels = Vec::new();
        for site in mine.iter().filter(|o| o.building) {
            let (list, ctx) = (&*frame.list, &*frame.ctx);
            let builder = mine
                .iter()
                .filter(|o| o.is("DOZER") && !busy.contains(&o.id))
                .filter(|o| !orders.iter().any(|&(b, _, _)| b == o.id))
                .filter(|o| act::can_resume_construction_of(list, ctx, o.index, site.index))
                .min_by(|a, b| {
                    (a.is("HARVESTER"), flat(a.position, site.position))
                        .partial_cmp(&(b.is("HARVESTER"), flat(b.position, site.position)))
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
            if let Some(b) = builder {
                orders.push((b.id, site.id, site.template));
                continue;
            }
            // No progress for a while with its builder elsewhere (a worker
            // that went back to its supplies keeps the task): its builder
            // is told to resume it.
            let pct = list.objects[site.index].construction_percent;
            let progress = self.progress.entry(site.id).or_insert((pct, now));
            if pct > progress.0 {
                *progress = (pct, now);
            } else if now > progress.1 + 900 {
                let owner = list.objects[site.index].builder;
                let truck = list.find(owner).is_some_and(|i| as_truck(list, i));
                if truck {
                    // Its worker will not come: the site is cancelled (and
                    // paid back) for the plan to place again.
                    cancels.push(site.id);
                } else if mine.iter().any(|o| o.id == owner) {
                    orders.push((owner, site.id, site.template));
                }
                *progress = (pct, now);
            }
        }
        self.progress
            .retain(|id, _| mine.iter().any(|o| o.id == *id && o.building));
        for site in cancels {
            Self::select(frame, &[site]);
            frame.commands.append(GameMessage::new(
                MSG_DOZER_CANCEL_CONSTRUCT,
                frame.human as i32,
            ));
        }
        for (builder, site, plan) in orders {
            Self::select(frame, &[builder]);
            let mut m = GameMessage::new(MSG_RESUME_CONSTRUCTION, frame.human as i32);
            m.append_object_id_argument(site);
            frame.commands.append(m);
            self.building.push(Order {
                kind: "",
                plan,
                since: now,
                count: 0,
                builder,
                site: [f32::MAX; 3],
                placed: true,
            });
        }
    }

    /// Keeps each harvester at a dock one of the bot's supply centres
    /// serves, rather than at a far pile it found itself.
    fn harvest(&mut self, frame: &mut LiveFrame<'_, '_>, mine: &[Seen]) {
        let docks: Vec<([f32; 3], ObjectId)> = Self::docks(frame, mine, [0.0; 3])
            .into_iter()
            .filter(|d| d.1)
            .map(|d| (d.0, d.2))
            .collect();
        self.harvesting
            .retain(|h, d| mine.iter().any(|o| o.id == *h) && docks.iter().any(|x| x.1 == *d));
        if docks.is_empty() {
            return;
        }
        // Builders of the orders and of anything still under construction.
        let mut building: Vec<ObjectId> = self.building.iter().map(|b| b.builder).collect();
        building.extend(
            mine.iter()
                .filter(|o| o.building)
                .map(|o| frame.list.objects[o.index].builder),
        );
        let harvesters: Vec<&Seen> = mine
            .iter()
            // A GLA worker finds its own pile and is the builder too.
            .filter(|o| o.is("HARVESTER") && !o.is("DOZER") && !building.contains(&o.id))
            .collect();
        for h in harvesters {
            let near = docks.iter().any(|d| flat(d.0, h.position) < 450.0);
            if near && self.harvesting.contains_key(&h.id) {
                continue;
            }
            if near && !self.harvesting.contains_key(&h.id) {
                // Working a served dock already.
                let d = docks
                    .iter()
                    .min_by(|a, b| flat(a.0, h.position).total_cmp(&flat(b.0, h.position)))
                    .map(|d| d.1);
                if let Some(d) = d {
                    self.harvesting.insert(h.id, d);
                }
                continue;
            }
            // The served dock with the fewest harvesters.
            let Some(dock) = docks
                .iter()
                .min_by_key(|d| self.harvesting.values().filter(|&&x| x == d.1).count())
                .map(|d| d.1)
            else {
                continue;
            };
            self.harvesting.insert(h.id, dock);
            Self::select(frame, &[h.id]);
            let mut m = GameMessage::new(MSG_DOCK, frame.human as i32);
            m.append_object_id_argument(dock);
            frame.commands.append(m);
        }
    }

    /// Sends a soldier to capture each tech building on the bot's half of
    /// the map (oil derricks pay a bonus and an income).
    fn capture(&mut self, frame: &mut LiveFrame<'_, '_>, mine: &[Seen]) {
        let now = frame.ctx.frame;
        let player = frame.human;
        let Some(centre) = mine
            .iter()
            .find(|o| o.is("COMMANDCENTER"))
            .map(|o| o.position)
        else {
            return;
        };
        let enemy_home = self.enemy_start.unwrap_or(centre);
        let (list, ctx) = (&*frame.list, &*frame.ctx);
        // Done, dead or given up.
        self.capturing.retain(|&target, &mut (unit, since, _)| {
            let target_alive = list.find(target).is_some_and(|t| {
                !list.objects[t].effectively_dead && owner(ctx, list, t) != player
            });
            target_alive && mine.iter().any(|o| o.id == unit) && now < since + 2400
        });
        let targets: Vec<(ObjectId, usize, [f32; 3])> = list
            .registered
            .iter()
            .copied()
            .filter(|&i| {
                let o = &list.objects[i];
                ctx.things.templates[o.template].kind_of & kind_bit("TECH_BUILDING") != 0
                    && !o.effectively_dead
                    && owner(ctx, list, i) != player
                    && flat(o.position, centre) < flat(o.position, enemy_home)
            })
            .map(|i| (list.objects[i].id, i, list.objects[i].position))
            .collect();
        let mut orders = Vec::new();
        for (target, index, at) in targets {
            let assigned = self.capturing.get(&target).map(|&(u, _, _)| u);
            let ordered = self.capturing.get(&target).map_or(0, |&(_, _, o)| o);
            let capturers: Vec<(&Seen, Vec<u8>)> = mine
                .iter()
                .filter(|o| !self.wave.contains(&o.id))
                .filter(|o| {
                    assigned.map_or(!self.capturing.values().any(|&(u, _, _)| u == o.id), |u| {
                        u == o.id
                    })
                })
                .filter_map(|o| {
                    act::power_of_type(list, ctx, o.index, "SPECIAL_INFANTRY_CAPTURE_BUILDING")
                        .map(|p| (o, p.name.clone()))
                })
                .collect();
            let Some((unit, power)) = capturers
                .into_iter()
                .min_by(|a, b| flat(a.0.position, at).total_cmp(&flat(b.0.position, at)))
            else {
                continue;
            };
            if ordered != 0 && now < ordered + 900 {
                continue;
            }
            if oxide_hour_core::env::var_os("OXIDE_HOUR_BOT_TRACE").is_some()
                && now.is_multiple_of(900)
            {
                eprintln!(
                    "bot: capture {target:?} by {:?} power {} ready {:?} can {} at {:.0}",
                    unit.id,
                    String::from_utf8_lossy(&power),
                    act::percent_ready(list, ctx, unit.index, &power),
                    act::can_do_special_power_at_object(list, ctx, unit.index, index, &power),
                    flat(unit.position, at)
                );
            }
            let mut captured = false;
            if act::can_do_special_power_at_object(list, ctx, unit.index, index, &power) {
                captured = true;
                let Some(id) = act::special_power_id(ctx, &power) else {
                    continue;
                };
                let options = client::command_buttons(list, ctx, unit.index)
                    .into_iter()
                    .map(|b| &ctx.commands.buttons[b])
                    .find(|b| b.special_power.as_deref() == Some(power.as_slice()))
                    .map_or(0, |b| b.options);
                let mut g = GameMessage::new(MSG_DO_SPECIAL_POWER_AT_OBJECT, player as i32);
                g.append_integer_argument(id as i32);
                g.append_object_id_argument(target);
                g.append_integer_argument(options as i32);
                g.append_object_id_argument(unit.id);
                orders.push((None, g));
            } else if flat(unit.position, at) > 120.0 {
                // Unseen or the power charging: walk there first.
                let mut g = GameMessage::new(MSG_DO_ATTACKMOVETO, player as i32);
                g.append_location_argument(at);
                orders.push((Some(unit.id), g));
            }
            let entry = self.capturing.entry(target).or_insert((unit.id, now, 0));
            if captured {
                entry.2 = now;
            }
        }
        for (select, g) in orders {
            if let Some(unit) = select {
                Self::select(frame, &[unit]);
            }
            frame.commands.append(g);
        }
    }

    /// Buys the player upgrades in [`UPGRADES`] once a structure offers
    /// them and there is money to spare.
    fn upgrades(&mut self, frame: &mut LiveFrame<'_, '_>, mine: &[Seen]) {
        let player = frame.human;
        let (list, ctx) = (&*frame.list, &mut *frame.ctx);
        let money = i64::from(ctx.players.players[player].money);
        for o in mine.iter().filter(|o| o.is("STRUCTURE") && !o.building) {
            for b in client::command_buttons(list, ctx, o.index) {
                let button = &ctx.commands.buttons[b];
                if GUI_COMMAND_NAMES[button.command] != "PLAYER_UPGRADE" {
                    continue;
                }
                let Some(key) = button.upgrade_template else {
                    continue;
                };
                let Some(upgrade) = ctx
                    .upgrades
                    .templates
                    .iter()
                    .rposition(|u| u.name_key == key)
                else {
                    continue;
                };
                let u = &ctx.upgrades.templates[upgrade];
                let name = String::from_utf8_lossy(&u.name);
                if !UPGRADES.iter().any(|w| name.contains(w)) {
                    continue;
                }
                let p = &ctx.players.players[player];
                let mask = oxide_hour_logic::upgrade::template_mask(u);
                if (p.upgrades_in_progress | p.upgrades_completed) & mask != 0
                    || money < i64::from(u.cost) + if name.contains(UPGRADES[0]) { 0 } else { 1500 }
                    || !client::can_produce_upgrade(list, ctx, o.index, upgrade)
                {
                    continue;
                }
                Self::select(frame, &[o.id]);
                let mut m = GameMessage::new(MSG_QUEUE_UPGRADE, player as i32);
                m.append_object_id_argument(o.id);
                m.append_integer_argument(key as i32);
                frame.commands.append(m);
                return;
            }
        }
    }

    /// Buys sciences and fires charged shortcut powers.
    fn generals(&mut self, frame: &mut LiveFrame<'_, '_>, mine: &[Seen]) -> io::Result<()> {
        let player = frame.human;
        let ctx = &*frame.ctx;
        let p = &ctx.players.players[player];
        // The sciences the shortcut bar's powers need.
        let template = p.template.map(|t| &ctx.player_templates.templates[t]);
        let shortcut_buttons: Vec<usize> = template
            .and_then(|t| ctx.commands.find_set(&t.special_power_shortcut_command_set))
            .map(|s| {
                ctx.commands.sets[s]
                    .buttons
                    .iter()
                    .flatten()
                    .copied()
                    .collect()
            })
            .unwrap_or_default();
        if p.science_purchase_points > 0 {
            let wanted: Vec<ScienceType> = shortcut_buttons
                .iter()
                .filter_map(|&b| ctx.commands.buttons[b].special_power.as_deref())
                .filter_map(|n| ctx.special_powers.find(n))
                .map(|power| power.required_science)
                .collect();
            let sets: Vec<usize> = template
                .map(|t| {
                    [
                        &t.purchase_science_command_set_rank1,
                        &t.purchase_science_command_set_rank3,
                        &t.purchase_science_command_set_rank8,
                    ]
                    .iter()
                    .filter_map(|n| ctx.commands.find_set(n))
                    .collect()
                })
                .unwrap_or_default();
            let can_buy = |st: ScienceType| {
                !p.has_science(st)
                    && ctx.sciences.find(st).is_some_and(|si| {
                        si.purchase_point_cost > 0
                            && si.purchase_point_cost <= p.science_purchase_points
                            && si.prerequisite_sciences.iter().all(|&s| p.has_science(s))
                    })
                    && !p.sciences_disabled.contains(&st)
                    && !p.sciences_hidden.contains(&st)
            };
            let candidates: Vec<ScienceType> = sets
                .iter()
                .flat_map(|&s| ctx.commands.sets[s].buttons.iter().flatten())
                .filter_map(|&b| ctx.commands.buttons[b].science.first().copied())
                .filter(|&st| can_buy(st))
                .collect();
            let pick = candidates
                .iter()
                .find(|st| wanted.contains(st))
                .or(candidates.first())
                .copied();
            if let Some(st) = pick {
                let mut m = GameMessage::new(MSG_PURCHASE_SCIENCE, player as i32);
                m.append_integer_argument(st as i32);
                frame.commands.append(m);
                self.stats.sciences += 1;
            }
        }
        // Charged shortcut powers, each from its own source.
        let enemy = Self::objects(frame.list, frame.ctx, frame.computer);
        let centre = mine
            .iter()
            .find(|o| o.is("COMMANDCENTER"))
            .map_or([0.0; 3], |o| o.position);
        let mut targets: Vec<&Seen> = enemy.iter().collect();
        // Structures first (the base), then the units nearest home.
        targets.sort_by(|a, b| {
            b.is("STRUCTURE")
                .cmp(&a.is("STRUCTURE"))
                .then(flat(a.position, centre).total_cmp(&flat(b.position, centre)))
        });
        let mut orders = Vec::new();
        for source in mine.iter().filter(|o| !o.building) {
            let (list, ctx) = (&*frame.list, &*frame.ctx);
            for m in 0..list.objects[source.index].modules.len() {
                let Some(data) = module_data(list, ctx, source.index, m)
                    .and_then(ModuleData::special_power_module)
                else {
                    continue;
                };
                if data.scripted_special_power_only {
                    continue;
                }
                let Some(name) = data.special_power.as_deref() else {
                    continue;
                };
                let Some(power) = ctx.special_powers.find(name) else {
                    continue;
                };
                let has_science = power.required_science
                    == oxide_hour_data::science::SCIENCE_INVALID
                    || ctx.players.players[player].has_science(power.required_science);
                if !has_science
                    || act::percent_ready(list, ctx, source.index, name).is_none_or(|p| p < 1.0)
                {
                    continue;
                }
                // A unit's own ability (not on the shortcut bar) is used
                // with the bot's abilities on (`OXIDE_HOUR_BOT_ABILITIES`),
                // at enemies near it.
                let ability = !power.shortcut_power;
                if ability && !self.abilities {
                    continue;
                }
                // The shortcut button (or the unit's own button for an
                // ability) gives the options and the target kind.
                let own_buttons: Vec<usize> = if ability {
                    client::command_buttons(list, ctx, source.index)
                } else {
                    Vec::new()
                };
                let Some(button) = shortcut_buttons
                    .iter()
                    .chain(own_buttons.iter())
                    .map(|&b| &ctx.commands.buttons[b])
                    .find(|b| {
                        b.special_power
                            .as_deref()
                            .and_then(|n| ctx.special_powers.find(n))
                            .is_some_and(|q| q.power_type == power.power_type)
                    })
                else {
                    continue;
                };
                let options = button.options;
                let Some(power_id) = act::special_power_id(ctx, name) else {
                    continue;
                };
                let reach = |t: &&&Seen| !ability || flat(t.position, source.position) < 500.0;
                let mut msg = None;
                if options & act::need_object_target() != 0 {
                    for t in targets.iter().filter(reach) {
                        if act::can_do_special_power_at_object(
                            list,
                            ctx,
                            source.index,
                            t.index,
                            name,
                        ) {
                            let mut g =
                                GameMessage::new(MSG_DO_SPECIAL_POWER_AT_OBJECT, player as i32);
                            g.append_integer_argument(power_id as i32);
                            g.append_object_id_argument(t.id);
                            g.append_integer_argument(options as i32);
                            g.append_object_id_argument(source.id);
                            msg = Some(g);
                            break;
                        }
                    }
                } else if options & option_bit("NEED_TARGET_POS") != 0 {
                    for t in targets.iter().filter(reach) {
                        if act::can_do_special_power_at_location(
                            list,
                            ctx,
                            source.index,
                            t.position,
                            name,
                        )? {
                            if self.probe_at_object {
                                // The same power at the target object, as a
                                // hand-made message would send it: retail's
                                // `canDoSpecialPowerAtObject` refuses every
                                // location kind.
                                let mut p =
                                    GameMessage::new(MSG_DO_SPECIAL_POWER_AT_OBJECT, player as i32);
                                p.append_integer_argument(power_id as i32);
                                p.append_object_id_argument(t.id);
                                p.append_integer_argument(options as i32);
                                p.append_object_id_argument(source.id);
                                orders.push(p);
                            }
                            let mut g =
                                GameMessage::new(MSG_DO_SPECIAL_POWER_AT_LOCATION, player as i32);
                            g.append_integer_argument(power_id as i32);
                            g.append_location_argument(t.position);
                            g.append_real_argument(INVALID_ANGLE);
                            g.append_object_id_argument(INVALID_ID);
                            g.append_integer_argument(options as i32);
                            g.append_object_id_argument(source.id);
                            msg = Some(g);
                            break;
                        }
                    }
                } else if act::can_do_special_power(list, ctx, source.index, name) {
                    let mut g = GameMessage::new(MSG_DO_SPECIAL_POWER, player as i32);
                    g.append_integer_argument(power_id as i32);
                    g.append_integer_argument(options as i32);
                    g.append_object_id_argument(source.id);
                    msg = Some(g);
                }
                if let Some(g) = msg {
                    if oxide_hour_core::env::var_os("OXIDE_HOUR_BOT_TRACE").is_some() {
                        eprintln!(
                            "bot: frame {} power {}",
                            ctx.frame,
                            String::from_utf8_lossy(name)
                        );
                    }
                    orders.push(g);
                }
            }
        }
        for g in orders {
            frame.commands.append(g);
            self.stats.powers_fired += 1;
        }
        Ok(())
    }
}

/// Not in retail: the human seat summons the port's secret unit 150 units
/// east of its first command center, when [`crate::kaiju::kaiju_armed`]
/// allows it in `game`. Returns whether the message went.
pub fn summon_kaiju(frame: &mut LiveFrame<'_, '_>, game: crate::kaiju::KaijuGame) -> bool {
    if !crate::kaiju::kaiju_armed(game) {
        return false;
    }
    let player = frame.human;
    let (list, ctx) = (&*frame.list, &*frame.ctx);
    let centre = list.registered.iter().copied().find(|&i| {
        let o = &list.objects[i];
        !o.effectively_dead
            && owner(ctx, list, i) == player
            && ctx.things.templates[o.template].kind_of & kind_bit("COMMANDCENTER") != 0
    });
    let Some(centre) = centre else {
        return false;
    };
    let at = list.objects[centre].position;
    frame.commands.append(crate::kaiju::summon_message(
        player,
        [at[0] + 150.0, at[1], at[2]],
    ));
    true
}
