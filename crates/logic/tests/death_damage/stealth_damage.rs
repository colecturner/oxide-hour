//! `StealthUpdate::allowedToStealth`'s `STEALTH_NOT_WHILE_TAKING_DAMAGE`:
//! non-healing damage in the last frame or two prevents stealth, while
//! healing, the `0xffff_ffff` sentinel and older damage do not.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::DAMAGE_TYPE_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{attempt_damage, attempt_healing, BodyGlobals, DamageInfo};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::update::UpdateRef;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Ghost
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
    StealthForbiddenConditions = TAKING_DAMAGE
  End
End
Object HurtGhost
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 50.0
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
    StealthForbiddenConditions = TAKING_DAMAGE
  End
End
Object Control
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
  End
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// A new game with a neutral player and `Player_1`, both America.
fn new_game() -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    sides.validate_sides(&mut keys).unwrap();
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

fn stealth_type(name: &str) -> usize {
    DAMAGE_TYPE_NAMES.iter().position(|&n| n == name).unwrap()
}

fn is_stealthed(list: &ObjectList, made: usize) -> bool {
    // `OBJECT_STATUS_STEALTHED`.
    list.objects[made].status & (1 << 16) != 0
}

fn active_body(list: &mut ObjectList, made: usize) -> &mut oxide_hour_logic::body::ActiveBody {
    let module = list.objects[made].body.unwrap();
    match &mut list.objects[made].modules[module].state {
        ModuleState::ActiveBody(body) => body,
        _ => unreachable!("an active body"),
    }
}

/// Makes `name` on frame 0 and hands it to `f`.
fn with_object(name: &[u8], f: impl FnOnce(&mut ObjectList, &mut NewObjectContext<'_>, usize)) {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let mut list = ObjectList::default();
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 1000,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let template = data.things.find_index(name).unwrap();
    let made = new_object(&mut list, &mut ctx, template, player, 0).unwrap();
    f(&mut list, &mut ctx, made);
}

/// Makes `name` on frame 0 and runs frames `0..=last`, calling
/// `before_update` before each frame's update. Returns, for each frame, the
/// stealth status that frame's update left.
fn run_frames(
    name: &[u8],
    last: u32,
    mut before_update: impl FnMut(&mut ObjectList, &mut NewObjectContext<'_>, usize, u32),
) -> Vec<(u32, bool)> {
    let mut states = Vec::new();
    with_object(name, |list, ctx, made| {
        while ctx.frame <= last {
            let frame = ctx.frame;
            before_update(list, ctx, made, frame);
            update_objects(list, ctx).unwrap();
            states.push((frame, is_stealthed(list, made)));
        }
    });
    states
}

#[test]
fn taking_damage_blocks_stealth_for_two_frames() {
    let damage = DamageInfo {
        damage_type: stealth_type("SMALL_ARMS"),
        death_type: 0,
        source: None,
        amount: 5.0,
        kill: false,
        status_type: 0,
    };
    let states = run_frames(b"Ghost", 5, |list, ctx, made, frame| {
        if frame == 3 {
            attempt_damage(list, ctx, made, &damage).unwrap();
        }
    });
    // Allowed from frame 1 with a zero delay. Damage on frame 3 unstealths
    // it on that frame and the next; frame 5 is old enough to stealth again.
    let expected = [
        (0, false),
        (1, true),
        (2, true),
        (3, false),
        (4, false),
        (5, true),
    ];
    assert_eq!(states, expected);
}

#[test]
fn healing_damage_does_not_block_stealth() {
    let states = run_frames(b"HurtGhost", 5, |list, ctx, made, frame| {
        if frame == 3 {
            attempt_healing(list, ctx, made, 10.0, None).unwrap();
        }
    });
    let expected = [
        (0, false),
        (1, true),
        (2, true),
        (3, true),
        (4, true),
        (5, true),
    ];
    assert_eq!(states, expected);
}

#[test]
fn the_damage_sentinel_and_old_damage_allow_stealth() {
    // The timestamp starts at `0xffff_ffff`, which must not count as the
    // first frame's damage even though it is greater than `now - 1`.
    let sentinel = run_frames(b"Ghost", 3, |list, _ctx, made, frame| {
        if frame == 3 {
            let body = active_body(list, made);
            body.last_damage_type = stealth_type("SMALL_ARMS");
            body.last_damage_timestamp = 0xffff_ffff;
        }
    });
    assert_eq!(sentinel, [(0, false), (1, true), (2, true), (3, true)]);

    // Damage two frames back is older than `now - 1`.
    let old = run_frames(b"Ghost", 3, |list, _ctx, made, frame| {
        if frame == 3 {
            let body = active_body(list, made);
            body.last_damage_type = stealth_type("SMALL_ARMS");
            body.last_damage_timestamp = frame.wrapping_sub(2);
        }
    });
    assert_eq!(old, [(0, false), (1, true), (2, true), (3, true)]);
}

#[test]
fn the_unsigned_wrap_at_frame_zero_does_not_block_damage() {
    // At `now == 0`, `now - 1` wraps to `0xffff_ffff`, so a timestamp of 0
    // is not "a frame old or newer" and does not block stealth. Wake the
    // module for frame 0, which registration otherwise defers to frame 1.
    with_object(b"Ghost", |list, ctx, made| {
        let body = active_body(list, made);
        body.last_damage_type = stealth_type("SMALL_ARMS");
        body.last_damage_timestamp = 0;
        let module = list.objects[made]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Stealth { .. }))
            .expect("a stealth module");
        let phase = list.objects[made].modules[module]
            .update_phase(&ctx.things.templates[list.objects[made].template].behavior_modules);
        list.sleepy_updates.set_wake_frame(
            &mut list.objects,
            UpdateRef {
                object: made,
                module,
            },
            0,
            0,
            phase,
        );
        update_objects(list, ctx).unwrap();
        assert!(is_stealthed(list, made));
    });
}

#[test]
fn without_the_condition_damage_does_not_block_stealth() {
    let damage = DamageInfo {
        damage_type: stealth_type("SMALL_ARMS"),
        death_type: 0,
        source: None,
        amount: 5.0,
        kill: false,
        status_type: 0,
    };
    let states = run_frames(b"Control", 5, |list, ctx, made, frame| {
        if frame == 3 {
            attempt_damage(list, ctx, made, &damage).unwrap();
        }
    });
    let expected = [
        (0, false),
        (1, true),
        (2, true),
        (3, true),
        (4, true),
        (5, true),
    ];
    assert_eq!(states, expected);
}
