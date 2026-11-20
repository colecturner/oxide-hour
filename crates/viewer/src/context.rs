//! `play`'s context-sensitive commands: what a click on the world does with
//! the human's selection, as `CommandTranslator::evaluateContextCommand`
//! (`CommandXlat.cpp`) decides it, and the target modes of command buttons
//! that need a target (`GUICommandTranslator`). A click is evaluated on
//! the logic thread against the state the next frame starts from, through
//! the read-only `oxide_hour_logic::client_action` checks, and becomes the
//! same `GameMessage`s a replay records. A hover over the world is
//! evaluated the same way without a message, for the cursor's hint.

use crate::responses::Voice;
use oxide_hour_data::command::{CommandButton, GUI_COMMAND_NAMES};
use oxide_hour_data::special_power::SPECIAL_POWER_NAMES;
use oxide_hour_logic::client;
use oxide_hour_logic::client_action::{self as act, need_object_target, option_bit, Action, Rule};
use oxide_hour_logic::command_list::GameMessage;
use oxide_hour_logic::dispatch::selection::MSG_CREATE_SELECTED_GROUP_NO_SOUND;
use oxide_hour_logic::object::{NewObjectContext, ObjectId, ObjectList, INVALID_ID};
use oxide_hour_logic::player::Relationship;
use std::io;

// `GameMessage::Type` values, as the port's dispatcher numbers them.
pub const MSG_DO_WEAPON: i32 = 1037;
pub const MSG_DO_WEAPON_AT_LOCATION: i32 = 1038;
pub const MSG_DO_WEAPON_AT_OBJECT: i32 = 1039;
pub const MSG_DO_SPECIAL_POWER: i32 = 1040;
pub const MSG_DO_SPECIAL_POWER_AT_LOCATION: i32 = 1041;
pub const MSG_DO_SPECIAL_POWER_AT_OBJECT: i32 = 1042;
pub const MSG_SET_RALLY_POINT: i32 = 1043;
pub const MSG_EXIT: i32 = 1053;
pub const MSG_EVACUATE: i32 = 1054;
pub const MSG_COMBATDROP_AT_LOCATION: i32 = 1056;
pub const MSG_COMBATDROP_AT_OBJECT: i32 = 1057;
pub const MSG_DO_ATTACK_OBJECT: i32 = 1059;
pub const MSG_DO_FORCE_ATTACK_OBJECT: i32 = 1060;
pub const MSG_DO_FORCE_ATTACK_GROUND: i32 = 1061;
pub const MSG_GET_REPAIRED: i32 = 1062;
pub const MSG_GET_HEALED: i32 = 1063;
pub const MSG_DO_REPAIR: i32 = 1064;
pub const MSG_RESUME_CONSTRUCTION: i32 = 1065;
pub const MSG_ENTER: i32 = 1066;
pub const MSG_DOCK: i32 = 1067;
pub const MSG_DO_MOVETO: i32 = 1068;
pub const MSG_DO_ATTACKMOVETO: i32 = 1069;
pub const MSG_DO_FORCEMOVETO: i32 = 1070;
pub const MSG_ADD_WAYPOINT: i32 = 1071;
pub const MSG_DO_GUARD_POSITION: i32 = 1072;
pub const MSG_DO_GUARD_OBJECT: i32 = 1073;
pub const MSG_DO_STOP: i32 = 1074;
pub const MSG_INTERNET_HACK: i32 = 1076;
pub const MSG_TOGGLE_OVERCHARGE: i32 = 1078;
pub const MSG_SWITCH_WEAPONS: i32 = 1079;
pub const MSG_DO_SALVAGE: i32 = 1087;

/// `INVALID_ANGLE`.
const INVALID_ANGLE: f32 = -100.0;

/// `GUI_COMMAND_SPECIAL_POWER_FROM_SHORTCUT`.
const SHORTCUT: &str = "SPECIAL_POWER_FROM_SHORTCUT";

/// A command button waiting for its target (`InGameUI::setGUICommand`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pending {
    /// Into `ctx.commands.buttons`.
    pub button: usize,
    /// The object whose bar it came from.
    pub source: ObjectId,
}

/// A click (or the cursor's hover) on the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Click {
    /// The object picked under the cursor.
    pub target: Option<ObjectId>,
    /// The terrain under the cursor.
    pub pos: [f32; 3],
    /// Alt held: waypoint mode (`MSG_META_BEGIN_WAYPOINTS`).
    pub waypoint: bool,
    /// Ctrl held: force attack mode.
    pub force_attack: bool,
    /// An armed attack move (`isInAttackMoveToMode`).
    pub attack_move: bool,
    /// Force move mode (`isInForceMoveToMode`): whatever is under the
    /// cursor, the click is a move there, sent as `MSG_DO_FORCEMOVETO`.
    /// Retail's `CommandMap.ini` leaves `BEGIN_FORCEMOVE` commented out, so
    /// no key of the window's sets it.
    pub force_move: bool,
    pub command: Option<Pending>,
    /// A command click on the radar rather than the world (`LeftHUDInput`).
    pub radar: bool,
}

/// What a click would do, for the cursor and the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hint {
    Nothing,
    Move,
    Waypoint,
    AttackMove,
    Attack,
    ForceAttack,
    ForceAttackGround,
    Resume,
    Dock,
    Repair,
    GetRepaired,
    GetHealed,
    Enter,
    Hijack,
    CarBomb,
    Sabotage,
    Salvage,
    Capture,
    Hack,
    RallyPoint,
    Special,
    Weapon,
    Guard,
    CombatDrop,
    Evacuate,
    /// A target mode's target is not valid here.
    Invalid,
}

impl Hint {
    pub fn label(self) -> &'static str {
        match self {
            Hint::Nothing => "",
            Hint::Move => "MOVE",
            Hint::Waypoint => "WAYPOINT",
            Hint::AttackMove => "ATTACK MOVE",
            Hint::Attack => "ATTACK",
            Hint::ForceAttack | Hint::ForceAttackGround => "FORCE FIRE",
            Hint::Resume => "RESUME BUILD",
            Hint::Dock => "DOCK",
            Hint::Repair => "REPAIR",
            Hint::GetRepaired => "GET REPAIRED",
            Hint::GetHealed => "GET HEALED",
            Hint::Enter => "ENTER",
            Hint::Hijack => "HIJACK",
            Hint::CarBomb => "CAR BOMB",
            Hint::Sabotage => "SABOTAGE",
            Hint::Salvage => "SALVAGE",
            Hint::Capture => "CAPTURE",
            Hint::Hack => "HACK",
            Hint::RallyPoint => "RALLY POINT",
            Hint::Special => "ABILITY",
            Hint::Weapon => "FIRE",
            Hint::Guard => "GUARD",
            Hint::CombatDrop => "COMBAT DROP",
            Hint::Evacuate => "EVACUATE",
            Hint::Invalid => "INVALID",
        }
    }

    /// The selection's response: `pickAndPlayUnitVoiceResponse` as far as
    /// the client's voices go.
    pub fn voice(self) -> Option<Voice> {
        match self {
            Hint::Nothing | Hint::Invalid => None,
            Hint::Attack
            | Hint::ForceAttack
            | Hint::ForceAttackGround
            | Hint::Capture
            | Hint::Hack
            | Hint::Hijack
            | Hint::Sabotage
            | Hint::Special
            | Hint::Weapon => Some(Voice::Attack),
            _ => Some(Voice::Move),
        }
    }
}

/// The evaluation of a click.
#[derive(Debug, Clone)]
pub struct Outcome {
    pub hint: Hint,
    pub messages: Vec<GameMessage>,
    /// The target mode is over (`setGUICommand(NULL)`).
    pub command_done: bool,
}

impl Outcome {
    fn new(hint: Hint) -> Self {
        Self {
            hint,
            messages: Vec::new(),
            command_done: false,
        }
    }
}

/// One evaluated click, for the window: its voice and target mode, and
/// the autotest's log.
#[derive(Debug, Clone)]
pub struct Event {
    pub click: Click,
    pub hint: Hint,
    pub kinds: Vec<i32>,
    pub command_done: bool,
}

struct Eval<'a, 'b, 'c> {
    list: &'a ObjectList,
    ctx: &'b NewObjectContext<'c>,
    player: usize,
    selection: Vec<usize>,
    do_command: bool,
    out: Outcome,
}

impl Eval<'_, '_, '_> {
    fn message(&mut self, kind: i32) -> &mut GameMessage {
        self.out
            .messages
            .push(GameMessage::new(kind, self.player as i32));
        self.out.messages.last_mut().expect("just pushed")
    }

    fn emit(&mut self, hint: Hint, kind: i32, build: impl FnOnce(&mut GameMessage)) {
        self.out.hint = hint;
        if self.do_command {
            build(self.message(kind));
        }
    }

    fn can(&self, target: usize, action: Action, rule: Rule) -> io::Result<bool> {
        act::can_selection_do_action(
            self.list,
            self.ctx,
            &self.selection,
            Some(target),
            action,
            rule,
        )
    }

    fn id(&self, object: usize) -> ObjectId {
        self.list.objects[object].id
    }

    /// `issueMoveToLocationCommand`.
    fn move_to(&mut self, click: &Click, obj: Option<usize>) {
        let force_attackable = obj.is_some_and(|o| {
            self.ctx.things.templates[self.list.objects[o].template].kind_of
                & kind_bit("FORCEATTACKABLE")
                != 0
        });
        let pos = click.pos;
        if click.waypoint {
            self.emit(Hint::Waypoint, MSG_ADD_WAYPOINT, |m| {
                m.append_location_argument(pos);
            });
        } else if click.attack_move {
            self.emit(Hint::AttackMove, MSG_DO_ATTACKMOVETO, |m| {
                m.append_location_argument(pos);
            });
        } else if click.force_move {
            self.emit(Hint::Move, MSG_DO_FORCEMOVETO, |m| {
                m.append_location_argument(pos);
            });
        } else if click.force_attack && force_attackable {
            let id = self.id(obj.expect("force attackable"));
            self.emit(Hint::Attack, MSG_DO_ATTACK_OBJECT, |m| {
                m.append_object_id_argument(id);
            });
        } else {
            self.emit(Hint::Move, MSG_DO_MOVETO, |m| {
                m.append_location_argument(pos);
            });
        }
    }

    /// `createEnterMessage`.
    fn enter(&mut self, hint: Hint, target: usize) {
        let id = self.id(target);
        self.emit(hint, MSG_ENTER, |m| {
            m.append_object_id_argument(INVALID_ID);
            m.append_object_id_argument(id);
        });
    }

    /// `issueSpecialPowerCommand` with no specific source.
    fn special_power(
        &mut self,
        button: &CommandButton,
        target: Option<usize>,
        pos: [f32; 3],
        hint: Hint,
    ) {
        self.special_power_from(button, target, pos, hint, None);
    }

    /// `issueSpecialPowerCommand`: from the first selected object, or from
    /// `source` (`ignoreSelObj`, a shortcut's most ready source), whose id
    /// the message then names.
    fn special_power_from(
        &mut self,
        button: &CommandButton,
        target: Option<usize>,
        pos: [f32; 3],
        hint: Hint,
        source: Option<usize>,
    ) {
        let Some(power) = button.special_power.as_deref() else {
            return;
        };
        let Some(power_id) = act::special_power_id(self.ctx, power) else {
            return;
        };
        let options = button.options as i32;
        let specific = source.map_or(INVALID_ID, |s| self.id(s));
        let sent = self.out.messages.len();
        if button.options & need_object_target() != 0 {
            let Some(target) = target else {
                return;
            };
            let first = source.unwrap_or(self.selection[0]);
            let r = act::object_relationship(self.list, self.ctx, first, target);
            if !act::is_valid_relationship_target(button, r) {
                return;
            }
            let id = self.id(target);
            self.emit(hint, MSG_DO_SPECIAL_POWER_AT_OBJECT, |m| {
                m.append_integer_argument(power_id as i32);
                m.append_object_id_argument(id);
                m.append_integer_argument(options);
                m.append_object_id_argument(specific);
            });
        } else if button.options & option_bit("NEED_TARGET_POS") != 0 {
            let id = target.map_or(INVALID_ID, |t| self.id(t));
            self.emit(hint, MSG_DO_SPECIAL_POWER_AT_LOCATION, |m| {
                m.append_integer_argument(power_id as i32);
                m.append_location_argument(pos);
                m.append_real_argument(INVALID_ANGLE);
                m.append_object_id_argument(id);
                m.append_integer_argument(options);
                m.append_object_id_argument(specific);
            });
        } else {
            self.emit(hint, MSG_DO_SPECIAL_POWER, |m| {
                m.append_integer_argument(power_id as i32);
                m.append_integer_argument(options);
                m.append_object_id_argument(specific);
            });
        }
        // A power launched from a shortcut whose destination the player
        // steers afterwards selects its source (`MSG_CREATE_SELECTED_
        // GROUP_NO_SOUND`), as the uplink cannon and the gunship need.
        if let Some(source) = source {
            if self.out.messages.len() > sent
                && crate::generals::has_overridable_destination(self.list, self.ctx, source)
            {
                let id = self.id(source);
                let m = self.message(MSG_CREATE_SELECTED_GROUP_NO_SOUND);
                m.append_boolean_argument(true);
                m.append_object_id_argument(id);
            }
        }
    }

    /// `doFireWeaponCommand` (`GUICommandTranslator.cpp:117-207`), a fire
    /// button that is not a context command: unlike
    /// [`Self::fire_weapon`] (`issueFireWeaponCommand`) it tests
    /// `NEED_TARGET_POS` first, so a button that takes a position or an
    /// object (ShockWave's Sentry Drone scanner) fires at the ground
    /// clicked, naming a valid object under the cursor if there is one
    /// (`validUnderCursor`: the local player's relationship).
    fn fire_weapon_gui(&mut self, button: &CommandButton, target: Option<usize>, pos: [f32; 3]) {
        let (slot, shots) = (button.weapon_slot, button.max_shots_to_fire);
        let player = self.player;
        let valid = target
            .filter(|&t| {
                act::is_valid_relationship_target(
                    button,
                    act::player_relationship(self.list, self.ctx, player, t),
                )
            })
            .map(|t| self.id(t));
        match gui_fire_weapon(button.options, valid) {
            Some(GuiFire::AtLocation(id)) => {
                self.emit(Hint::Weapon, MSG_DO_WEAPON_AT_LOCATION, |m| {
                    m.append_integer_argument(slot);
                    m.append_location_argument(pos);
                    m.append_integer_argument(shots);
                    m.append_object_id_argument(id);
                });
            }
            Some(GuiFire::AtObject(id)) => {
                self.emit(Hint::Weapon, MSG_DO_WEAPON_AT_OBJECT, |m| {
                    m.append_integer_argument(slot);
                    m.append_object_id_argument(id);
                    m.append_integer_argument(shots);
                });
            }
            None => {}
        }
    }

    /// `issueFireWeaponCommand`.
    fn fire_weapon(&mut self, button: &CommandButton, target: Option<usize>, pos: [f32; 3]) {
        let (slot, shots) = (button.weapon_slot, button.max_shots_to_fire);
        if button.options & need_object_target() != 0 {
            let Some(target) = target else {
                return;
            };
            let first = self.selection[0];
            let r = act::object_relationship(self.list, self.ctx, first, target);
            if !act::is_valid_relationship_target(button, r) {
                return;
            }
            let id = self.id(target);
            if button.options & option_bit("ATTACK_OBJECTS_POSITION") != 0 {
                self.emit(Hint::Weapon, MSG_DO_WEAPON_AT_LOCATION, |m| {
                    m.append_integer_argument(slot);
                    m.append_location_argument(pos);
                    m.append_integer_argument(shots);
                    m.append_object_id_argument(id);
                });
            } else {
                self.emit(Hint::Weapon, MSG_DO_WEAPON_AT_OBJECT, |m| {
                    m.append_integer_argument(slot);
                    m.append_object_id_argument(id);
                    m.append_integer_argument(shots);
                });
            }
        } else if button.options & option_bit("NEED_TARGET_POS") != 0 {
            let id = target.map_or(INVALID_ID, |t| self.id(t));
            self.emit(Hint::Weapon, MSG_DO_WEAPON_AT_LOCATION, |m| {
                m.append_integer_argument(slot);
                m.append_location_argument(pos);
                m.append_integer_argument(shots);
                m.append_object_id_argument(id);
            });
        }
    }

    /// The first selected object's set's special power of one of `kinds`,
    /// as `evaluateContextCommand`'s "auto specials" look it up.
    fn auto_special(&self, kinds: &[&str]) -> Option<CommandButton> {
        let first = *self.selection.first()?;
        client::command_buttons(self.list, self.ctx, first)
            .into_iter()
            .map(|b| &self.ctx.commands.buttons[b])
            .find(|b| {
                GUI_COMMAND_NAMES[b.command] == "SPECIAL_POWER"
                    && b.special_power
                        .as_deref()
                        .and_then(|p| self.ctx.special_powers.find(p))
                        .and_then(|p| SPECIAL_POWER_NAMES.get(p.power_type))
                        .is_some_and(|k| kinds.contains(k))
            })
            .cloned()
    }
}

fn kind_bit(name: &str) -> u128 {
    1 << oxide_hour_data::thing::KIND_OF_NAMES
        .iter()
        .position(|k| *k == name)
        .expect("a KindOf name")
}

/// Evaluates `click` for `player`'s current selection: the messages it
/// sends when `do_command`, and its hint either way.
pub fn evaluate(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    click: &Click,
    do_command: bool,
) -> io::Result<Outcome> {
    let selection: Vec<usize> = list
        .selections
        .current(player)
        .map(|s| s.ids().iter().filter_map(|&id| list.find(id)).collect())
        .unwrap_or_default();
    let mut e = Eval {
        list,
        ctx,
        player,
        selection,
        do_command,
        out: Outcome::new(Hint::Nothing),
    };
    // A shortcut's target mode needs no selection: its source is the
    // player's most ready one (`areSelectedObjectsControllable() ||
    // GUI_COMMAND_SPECIAL_POWER_FROM_SHORTCUT`).
    let shortcut = click
        .command
        .is_some_and(|p| GUI_COMMAND_NAMES[ctx.commands.buttons[p.button].command] == SHORTCUT);
    if e.selection.is_empty() && !shortcut {
        return Ok(e.out);
    }
    let things = &ctx.things.templates;
    let is = |o: usize, name: &str| things[list.objects[o].template].kind_of & kind_bit(name) != 0;
    let mut obj = click
        .target
        .and_then(|id| list.find(id))
        .filter(|&o| !list.objects[o].effectively_dead);
    // A masked object is ground, but for shrubs and what may be force
    // attacked; so is the player's own mine.
    if obj.is_some_and(|o| {
        act::is_masked(list, o) && !is(o, "SHRUBBERY") && !is(o, "FORCEATTACKABLE")
    }) {
        obj = None;
    }
    if obj.is_some_and(|o| act::is_controlled_by(list, ctx, o, player) && is(o, "MINE")) {
        obj = None;
    }
    // Force move mode evaluates a position whatever was picked
    // (`CommandXlat.cpp:1453-1459`).
    if click.force_move {
        obj = None;
    }
    let drawable_in_way = obj;
    if !shortcut && !act::is_controllable(list, ctx, &e.selection, player) {
        return Ok(e.out);
    }
    if click.force_attack && click.command.is_none() {
        // `evaluateForceAttack`.
        match obj {
            Some(o) => {
                let mut any = false;
                for &s in &e.selection {
                    any |= act::can_attack_object(list, ctx, s, o, true)?;
                }
                if any {
                    let id = e.id(o);
                    e.emit(Hint::ForceAttack, MSG_DO_FORCE_ATTACK_OBJECT, |m| {
                        m.append_object_id_argument(id);
                    });
                }
            }
            None => {
                let mut any = false;
                for &s in &e.selection {
                    any |= oxide_hour_logic::ai::mood::is_able_to_attack(list, ctx, s)?;
                }
                if any {
                    let pos = click.pos;
                    e.emit(Hint::ForceAttackGround, MSG_DO_FORCE_ATTACK_GROUND, |m| {
                        m.append_location_argument(pos);
                    });
                }
            }
        }
        return Ok(e.out);
    }
    if click.waypoint && click.command.is_none() {
        e.move_to(click, obj);
        return Ok(e.out);
    }
    if let Some(pending) = click.command {
        let button = ctx.commands.buttons[pending.button].clone();
        let kind = GUI_COMMAND_NAMES[button.command];
        let context = button.options & option_bit("CONTEXTMODE_COMMAND") != 0;
        if context || matches!(kind, "SPECIAL_POWER" | "SPECIAL_POWER_FROM_SHORTCUT") {
            evaluate_gui_context(&mut e, click, &button, obj)?;
        } else {
            evaluate_gui_command(&mut e, click, &button, obj);
        }
        return Ok(e.out);
    }
    let force = click.force_attack;
    let Some(o) = obj else {
        // Ground: a rally point when every selected object takes one,
        // else a move.
        if act::can_selection_do_action(
            list,
            ctx,
            &e.selection,
            None,
            Action::SetRallyPoint,
            Rule::All,
        )? {
            let pos = click.pos;
            e.out.hint = Hint::RallyPoint;
            if do_command {
                for s in e.selection.clone() {
                    let id = e.id(s);
                    let m = e.message(MSG_SET_RALLY_POINT);
                    m.append_object_id_argument(id);
                    m.append_location_argument(pos);
                }
            }
            return Ok(e.out);
        }
        e.move_to(click, drawable_in_way);
        return Ok(e.out);
    };
    let id = e.id(o);
    if !force && e.can(o, Action::ResumeConstruction, Rule::Any)? {
        e.emit(Hint::Resume, MSG_RESUME_CONSTRUCTION, |m| {
            m.append_object_id_argument(id);
        });
    } else if !force && e.can(o, Action::DockAt, Rule::All)? {
        e.emit(Hint::Dock, MSG_DOCK, |m| {
            m.append_object_id_argument(id);
        });
    } else if !force && e.can(o, Action::RepairObject, Rule::Any)? {
        e.emit(Hint::Repair, MSG_DO_REPAIR, |m| {
            m.append_object_id_argument(id);
        });
    } else if !force && e.can(o, Action::GetRepairedAt, Rule::Any)? {
        e.emit(Hint::GetRepaired, MSG_GET_REPAIRED, |m| {
            m.append_object_id_argument(id);
        });
    } else if !force && e.can(o, Action::GetHealedAt, Rule::Any)? {
        e.emit(Hint::GetHealed, MSG_GET_HEALED, |m| {
            m.append_object_id_argument(id);
        });
    } else if !force && e.can(o, Action::HijackVehicle, Rule::Any)? {
        e.enter(Hint::Hijack, o);
    } else if !force && e.can(o, Action::ConvertToCarBomb, Rule::Any)? {
        e.enter(Hint::CarBomb, o);
    } else if !force && e.can(o, Action::SabotageBuilding, Rule::Any)? {
        e.enter(Hint::Sabotage, o);
    } else if !force && act::can_selection_salvage(list, ctx, &e.selection, o) {
        let pos = list.objects[o].position;
        e.emit(Hint::Salvage, MSG_DO_SALVAGE, |m| {
            m.append_location_argument(pos);
        });
    } else if !force
        && e.can(
            o,
            Action::EnterObject {
                check_capacity: true,
            },
            Rule::Any,
        )?
    {
        e.enter(Hint::Enter, o);
    } else if act::can_selection_attack(list, ctx, &e.selection, o, force)? {
        e.emit(Hint::Attack, MSG_DO_ATTACK_OBJECT, |m| {
            m.append_object_id_argument(id);
        });
    } else if e.can(o, Action::CaptureBuilding, Rule::Any)? {
        if let Some(b) = e.auto_special(&[
            "SPECIAL_BLACKLOTUS_CAPTURE_BUILDING",
            "SPECIAL_INFANTRY_CAPTURE_BUILDING",
        ]) {
            e.special_power(&b, Some(o), click.pos, Hint::Capture);
        }
    } else if e.can(o, Action::DisableVehicleViaHacking, Rule::Any)? {
        if let Some(b) = e.auto_special(&["SPECIAL_BLACKLOTUS_DISABLE_VEHICLE_HACK"]) {
            e.special_power(&b, Some(o), click.pos, Hint::Hack);
        }
    } else if e.can(o, Action::StealCashViaHacking, Rule::Any)? {
        if let Some(b) = e.auto_special(&["SPECIAL_BLACKLOTUS_STEAL_CASH_HACK"]) {
            e.special_power(&b, Some(o), click.pos, Hint::Hack);
        }
    } else if e.can(o, Action::DisableBuildingViaHacking, Rule::Any)? {
        if let Some(b) = e.auto_special(&["SPECIAL_HACKER_DISABLE_BUILDING"]) {
            e.special_power(&b, Some(o), click.pos, Hint::Hack);
        }
    }
    // Anything else picked (one's own, an ally's) does nothing: the click
    // was a selection.
    Ok(e.out)
}

/// The context and special-power target modes of `evaluateContextCommand`.
fn evaluate_gui_context(
    e: &mut Eval<'_, '_, '_>,
    click: &Click,
    button: &CommandButton,
    mut obj: Option<usize>,
) -> io::Result<()> {
    let (list, ctx) = (e.list, e.ctx);
    let things = &ctx.things.templates;
    let is = |o: usize, name: &str| things[list.objects[o].template].kind_of & kind_bit(name) != 0;
    if obj.is_some_and(|o| is(o, "SHRUBBERY"))
        && button.options & option_bit("ALLOW_SHRUBBERY_TARGET") == 0
    {
        obj = None;
    }
    if obj.is_some_and(|o| is(o, "MINE")) && button.options & option_bit("ALLOW_MINE_TARGET") == 0 {
        obj = None;
    }
    if let Some(o) = obj {
        if button.options & need_object_target() != 0 {
            let r = act::player_relationship(list, ctx, e.player, o);
            let wanted = match r {
                Relationship::Allies => "NEED_TARGET_ALLY_OBJECT",
                Relationship::Enemies => "NEED_TARGET_ENEMY_OBJECT",
                Relationship::Neutral => "NEED_TARGET_NEUTRAL_OBJECT",
            };
            if button.options & option_bit(wanted) == 0 {
                obj = None;
            }
        }
    }
    let kind = GUI_COMMAND_NAMES[button.command];
    let sel = e.selection.clone();
    // A shortcut's source, looked up again at the click.
    let shortcut_source = (kind == SHORTCUT)
        .then(|| {
            let power = button
                .special_power
                .as_deref()
                .and_then(|p| ctx.special_powers.find(p))?;
            crate::generals::most_ready_source(list, ctx, e.player, Some(power.power_type))
        })
        .flatten();
    let any = |action: Action| -> io::Result<bool> {
        match obj {
            Some(o) => act::can_selection_do_action(list, ctx, &sel, Some(o), action, Rule::Any),
            None => Ok(false),
        }
    };
    let valid = match kind {
        "CONVERT_TO_CARBOMB" => any(Action::ConvertToCarBomb)?,
        "HIJACK_VEHICLE" => any(Action::HijackVehicle)?,
        "SABOTAGE_BUILDING" => any(Action::SabotageBuilding)?,
        "SPECIAL_POWER" => act::can_selection_do_special_power(
            list,
            ctx,
            &sel,
            button,
            obj,
            Some(click.pos),
            Rule::Any,
        )?,
        // `canSelectedObjectsDoSpecialPower` for the source alone.
        SHORTCUT => match shortcut_source {
            Some(source) => act::can_selection_do_special_power(
                list,
                ctx,
                &[source],
                button,
                obj,
                Some(click.pos),
                Rule::Any,
            )?,
            None => false,
        },
        // `canSelectedObjectsEffectivelyUseWeapon` is left to the logic's
        // own weapon checks; a target of the wanted kind is valid.
        "FIRE_WEAPON" => button.options & need_object_target() == 0 || obj.is_some(),
        "COMBATDROP" => match obj {
            None => true,
            Some(o) => act::can_selection_do_action(
                list,
                ctx,
                &sel,
                Some(o),
                Action::EnterObject {
                    check_capacity: false,
                },
                Rule::Any,
            )?,
        },
        _ => false,
    };
    if !valid {
        e.out.hint = Hint::Invalid;
        return Ok(());
    }
    match kind {
        "CONVERT_TO_CARBOMB" => e.enter(Hint::CarBomb, obj.expect("valid")),
        "HIJACK_VEHICLE" => e.enter(Hint::Hijack, obj.expect("valid")),
        "SABOTAGE_BUILDING" => e.enter(Hint::Sabotage, obj.expect("valid")),
        "SPECIAL_POWER" => e.special_power(button, obj, click.pos, Hint::Special),
        SHORTCUT => e.special_power_from(button, obj, click.pos, Hint::Special, shortcut_source),
        "FIRE_WEAPON" => e.fire_weapon(button, obj, click.pos),
        "COMBATDROP" => match obj {
            Some(o) if button.options & need_object_target() != 0 => {
                let id = e.id(o);
                e.emit(Hint::CombatDrop, MSG_COMBATDROP_AT_OBJECT, |m| {
                    m.append_object_id_argument(id);
                });
            }
            _ if button.options & option_bit("NEED_TARGET_POS") != 0 => {
                let pos = click.pos;
                e.emit(Hint::CombatDrop, MSG_COMBATDROP_AT_LOCATION, |m| {
                    m.append_location_argument(pos);
                });
            }
            _ => {}
        },
        _ => {}
    }
    if e.out.hint == Hint::Nothing {
        e.out.hint = Hint::Invalid;
    } else {
        e.out.command_done = e.do_command;
    }
    Ok(())
}

/// What `doFireWeaponCommand` sends for a click: the object id is the
/// valid object under the cursor, or `INVALID_ID` at a location.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GuiFire {
    AtLocation(ObjectId),
    AtObject(ObjectId),
}

/// `doFireWeaponCommand`'s order (`GUICommandTranslator.cpp:144-186`):
/// `NEED_TARGET_POS` first, whatever object options the button also has,
/// then an object target, which needs a valid object under the cursor.
fn gui_fire_weapon(options: u32, valid_target: Option<ObjectId>) -> Option<GuiFire> {
    if options & option_bit("NEED_TARGET_POS") != 0 {
        Some(GuiFire::AtLocation(valid_target.unwrap_or(INVALID_ID)))
    } else if options & need_object_target() != 0 {
        valid_target.map(GuiFire::AtObject)
    } else {
        None
    }
}

/// `GUICommandTranslator`'s target modes that are not context commands:
/// fire a weapon, evacuate at a spot, guard, attack-move and a rally
/// point. A guard button whose options take an object target guards a
/// valid one under the cursor (`doGuardCommand`,
/// `GUICommandTranslator.cpp:209-260`); no stock button's do, so the stock
/// ones guard a position.
fn evaluate_gui_command(
    e: &mut Eval<'_, '_, '_>,
    click: &Click,
    button: &CommandButton,
    obj: Option<usize>,
) {
    let pos = click.pos;
    match GUI_COMMAND_NAMES[button.command] {
        "FIRE_WEAPON" => {
            if button.options & (need_object_target() | option_bit("NEED_TARGET_POS")) != 0 {
                e.fire_weapon_gui(button, obj, pos);
            } else {
                let (slot, shots) = (button.weapon_slot, button.max_shots_to_fire);
                e.emit(Hint::Weapon, MSG_DO_WEAPON, |m| {
                    m.append_integer_argument(slot);
                    m.append_integer_argument(shots);
                });
            }
        }
        "EVACUATE" => {
            if button.options & option_bit("NEED_TARGET_POS") != 0 {
                e.emit(Hint::Evacuate, MSG_EVACUATE, |m| {
                    m.append_location_argument(pos);
                });
            }
        }
        mode @ ("GUARD" | "GUARD_WITHOUT_PURSUIT" | "GUARD_FLYING_UNITS_ONLY") => {
            let guard_mode = match mode {
                "GUARD_WITHOUT_PURSUIT" => 1,
                "GUARD_FLYING_UNITS_ONLY" => 2,
                _ => 0,
            };
            // `validUnderCursor`: a picked object of a relationship the
            // button takes.
            let target = obj.filter(|&o| {
                button.options & need_object_target() != 0
                    && act::is_valid_relationship_target(
                        button,
                        act::player_relationship(e.list, e.ctx, e.player, o),
                    )
            });
            if let Some(target) = target {
                let id = e.id(target);
                e.emit(Hint::Guard, MSG_DO_GUARD_OBJECT, |m| {
                    m.append_object_id_argument(id);
                    m.append_integer_argument(guard_mode);
                });
            } else {
                let at = if button.options & option_bit("NEED_TARGET_POS") != 0 {
                    pos
                } else {
                    e.list.objects[e.selection[0]].position
                };
                e.emit(Hint::Guard, MSG_DO_GUARD_POSITION, |m| {
                    m.append_location_argument(at);
                    m.append_integer_argument(guard_mode);
                });
            }
        }
        "ATTACK_MOVE" => e.emit(Hint::AttackMove, MSG_DO_ATTACKMOVETO, |m| {
            m.append_location_argument(pos);
        }),
        "SET_RALLY_POINT" => {
            let id = e.id(e.selection[0]);
            e.emit(Hint::RallyPoint, MSG_SET_RALLY_POINT, |m| {
                m.append_object_id_argument(id);
                m.append_location_argument(pos);
            });
        }
        _ => {}
    }
    // Every one of these completes the mode, used or not.
    e.out.command_done = e.do_command;
    if e.out.hint == Hint::Nothing {
        e.out.hint = Hint::Invalid;
    }
}

/// A command click on the radar with a selection (`LeftHUDInput`): a
/// special power waiting for a position goes through the context command
/// with no object; an attack move goes there; anything else is a plain
/// move. Retail leaves the GUI command set after a radar click.
pub fn evaluate_radar(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    click: &Click,
    do_command: bool,
) -> io::Result<Outcome> {
    let button = click
        .command
        .and_then(|p| ctx.commands.buttons.get(p.button));
    let kind = button.map(|b| GUI_COMMAND_NAMES[b.command]);
    let special = matches!(kind, Some("SPECIAL_POWER" | "SPECIAL_POWER_FROM_SHORTCUT"))
        && button.is_some_and(|b| b.options & option_bit("NEED_TARGET_POS") != 0);
    if special {
        let world = Click {
            target: None,
            radar: false,
            ..*click
        };
        let mut out = evaluate(list, ctx, player, &world, do_command)?;
        out.command_done = false;
        return Ok(out);
    }
    let selection: Vec<usize> = list
        .selections
        .current(player)
        .map(|s| s.ids().iter().filter_map(|&id| list.find(id)).collect())
        .unwrap_or_default();
    let mut e = Eval {
        list,
        ctx,
        player,
        selection,
        do_command,
        out: Outcome::new(Hint::Nothing),
    };
    if e.selection.is_empty() {
        return Ok(e.out);
    }
    let pos = click.pos;
    let (hint, message) = if click.attack_move || kind == Some("ATTACK_MOVE") {
        (Hint::AttackMove, MSG_DO_ATTACKMOVETO)
    } else {
        (Hint::Move, MSG_DO_MOVETO)
    };
    e.emit(hint, message, |m| {
        m.append_location_argument(pos);
    });
    Ok(e.out)
}

/// The logic thread's turn: each click the window queued is evaluated and
/// its messages join the frame's command list (in the order clicked);
/// the hover gives the cursor's hint. A click whose evaluation fails is
/// logged and dropped, as an invalid click does nothing.
pub fn run_clicks(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    clicks: Vec<Click>,
    hover: Option<Click>,
) -> (Vec<GameMessage>, Vec<Event>, Hint) {
    let mut messages = Vec::new();
    let mut events = Vec::new();
    for click in clicks {
        let evaluated = if click.radar {
            evaluate_radar(list, ctx, player, &click, true)
        } else {
            evaluate(list, ctx, player, &click, true)
        };
        match evaluated {
            Ok(out) => {
                events.push(Event {
                    click,
                    hint: out.hint,
                    kinds: out.messages.iter().map(|m| m.kind).collect(),
                    command_done: out.command_done,
                });
                messages.extend(out.messages);
            }
            Err(error) => eprintln!("context: click not evaluated: {error}"),
        }
    }
    let hint = hover
        .and_then(|h| evaluate(list, ctx, player, &h, false).ok())
        .map_or(Hint::Nothing, |o| o.hint);
    (messages, events, hint)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ShockWave's Sentry Drone scanner (and its many ground-attack
    /// buttons) take a position or an enemy or neutral object, as a fire
    /// button that is not a context command: a click on bare ground fires
    /// at it, and one on a valid object names it, as `doFireWeaponCommand`
    /// does. The context path's object-first order left ground clicks
    /// doing nothing.
    #[test]
    fn a_position_or_object_fire_button_fires_at_bare_ground() {
        let scanner = option_bit("OK_FOR_MULTI_SELECT")
            | option_bit("NEED_TARGET_ENEMY_OBJECT")
            | option_bit("NEED_TARGET_NEUTRAL_OBJECT")
            | option_bit("NEED_TARGET_POS");
        assert_eq!(
            gui_fire_weapon(scanner, None),
            Some(GuiFire::AtLocation(INVALID_ID))
        );
        assert_eq!(
            gui_fire_weapon(scanner, Some(42)),
            Some(GuiFire::AtLocation(42))
        );
        let object_only = option_bit("NEED_TARGET_ENEMY_OBJECT");
        assert_eq!(gui_fire_weapon(object_only, None), None);
        assert_eq!(
            gui_fire_weapon(object_only, Some(7)),
            Some(GuiFire::AtObject(7))
        );
        let position_only = option_bit("NEED_TARGET_POS");
        assert_eq!(
            gui_fire_weapon(position_only, None),
            Some(GuiFire::AtLocation(INVALID_ID))
        );
    }

    /// End to end in ShockWave (opt-in: `OXIDE_HOUR_INSTALL` and
    /// `OXIDE_HOUR_MOD_DIR` naming the mod): a selected Sentry Drone in
    /// its scanner's target mode, a click on bare ground, and the logic
    /// fires the scanner there (its trail projectile appears).
    #[test]
    fn a_sentry_drones_scanner_fires_at_the_ground_clicked() -> io::Result<()> {
        use oxide_hour_logic::dispatch::selection::MSG_CREATE_SELECTED_GROUP;
        use oxide_hour_logic::object::{new_object, set_position};
        use oxide_hour_tools::headless::{
            profile_from_env, run_skirmish, InstallPaths, ScenarioOptions, SkirmishOptions,
        };
        let (Some(game), true) = (
            oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL"),
            oxide_hour_core::env::var_os("OXIDE_HOUR_MOD_DIR").is_some(),
        ) else {
            eprintln!("skipped: set OXIDE_HOUR_INSTALL and OXIDE_HOUR_MOD_DIR (ShockWave)");
            return Ok(());
        };
        let base =
            oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(std::path::PathBuf::from);
        let paths = InstallPaths::new(game, base).with_profile(profile_from_env()?);
        let options = SkirmishOptions {
            scenario: ScenarioOptions {
                map: Some("Tournament Desert".to_owned()),
                seed: 3,
                start_frame: 0,
                frames: 400,
            },
            ..SkirmishOptions::default()
        };
        let (mut drone, mut button, mut ground) = (None::<ObjectId>, None::<usize>, [0.0f32; 3]);
        let (mut sent, mut trail) = (false, false);
        run_skirmish(&paths, &options, |f| {
            let frame = f.ctx.frame;
            if frame == 30 {
                let Some(t) = f.ctx.things.find_index(b"AmericaVehicleSentryDrone") else {
                    return Ok(false);
                };
                button = f
                    .ctx
                    .commands
                    .buttons
                    .iter()
                    .position(|b| b.name == b"Command_SentryDroneScanner");
                let team = f.ctx.players.players[f.human].default_team;
                let i = new_object(f.list, f.ctx, t, team, 0)?;
                let at = [1200.0, 1200.0, 0.0];
                set_position(f.list, f.ctx, i, at)?;
                let id = f.list.objects[i].id;
                drone = Some(id);
                ground = [at[0] + 150.0, at[1], f.list.objects[i].position[2]];
                let mut select = GameMessage::new(MSG_CREATE_SELECTED_GROUP, f.human as i32);
                select.append_boolean_argument(true);
                select.append_object_id_argument(id);
                f.commands.append(select);
            } else if frame == 35 {
                let (Some(source), Some(b)) = (drone, button) else {
                    return Ok(false);
                };
                let click = Click {
                    target: None,
                    pos: ground,
                    waypoint: false,
                    force_attack: false,
                    attack_move: false,
                    force_move: false,
                    command: Some(Pending { button: b, source }),
                    radar: false,
                };
                let out = evaluate(f.list, f.ctx, f.human, &click, true)?;
                sent = out
                    .messages
                    .iter()
                    .any(|m| m.kind == MSG_DO_WEAPON_AT_LOCATION);
                for m in out.messages {
                    f.commands.append(m);
                }
            } else if frame > 35 {
                trail = f.list.registered.iter().any(|&i| {
                    let name = &f.ctx.things.templates[f.list.objects[i].template].name;
                    name.windows(13).any(|w| w == b"SentryScanner")
                });
                // A scanner fired in time is in flight within a few frames.
                return Ok(!trail && frame < 120);
            }
            Ok(true)
        })?;
        if drone.is_none() {
            eprintln!("skipped: no AmericaVehicleSentryDrone (not ShockWave)");
            return Ok(());
        }
        assert!(button.is_some(), "the scanner's button");
        assert!(sent, "a ground click sends MSG_DO_WEAPON_AT_LOCATION");
        assert!(trail, "the scanner fired: its trail or scan object exists");
        Ok(())
    }

    #[test]
    fn hints_have_labels_and_voices() {
        assert_eq!(Hint::Enter.label(), "ENTER");
        assert_eq!(Hint::Attack.voice(), Some(Voice::Attack));
        assert_eq!(Hint::Dock.voice(), Some(Voice::Move));
        assert_eq!(Hint::Invalid.voice(), None);
        assert_eq!(Hint::GetHealed.voice(), Some(Voice::Move));
    }
}
