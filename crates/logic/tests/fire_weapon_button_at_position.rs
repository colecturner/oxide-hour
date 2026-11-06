//! `Object::doCommandButtonAtPosition`'s `FIRE_WEAPON` + `NEED_TARGET_POS`
//! branch: a temporary lock on the button's weapon slot, then
//! `AIUpdateInterface::aiAttackPosition` with the button's shot limit
//! (Object.cpp, WeaponSet.cpp).

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::command_button::do_command_button_at_position;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, AttackStage, CommandSource, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::weapon::{Weapon, WeaponLock, WeaponStatus};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Weapon ButtonGun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 1
  ClipSize = 2
  ClipReloadTime = 100
  AutoReloadsClip = Yes
End
CommandButton Command_FireAtPosition
  Command = FIRE_WEAPON
  Options = NEED_TARGET_POS
  WeaponSlot = PRIMARY
  MaxShotsToFire = 2
End
CommandButton Command_FireAtObjectOnly
  Command = FIRE_WEAPON
  WeaponSlot = PRIMARY
End
Object Shooter
  KindOf = VEHICLE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY ButtonGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object NoAi
  KindOf = VEHICLE
  VisionRange = 200
  WeaponSet
    Conditions = None
    Weapon = PRIMARY ButtonGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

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
        set(b"playerIsHuman", DictValue::Bool(name == "Player_1"));
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    sides.validate_sides(&mut keys).unwrap();
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut game = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let own = players.players[1].default_team.unwrap();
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
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, own);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn button(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.commands.find_button(name).expect("a command button")
}

fn ai_module(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
}

fn machine(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiMachine {
    let module = ai_module(list, object).expect("an AI module");
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai.machine.as_ref().expect("a machine"),
        _ => unreachable!("an AI module"),
    }
}

fn attack_state(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AttackState {
    match &machine(list, object).state {
        AiStateId::Attack(state) => state,
        other => panic!("not an attack: {other:?}"),
    }
}

fn weapon(list: &ObjectList, object: usize) -> &Weapon {
    let set = &list.objects[object].weapon_set;
    set.weapons[set.current]
        .as_ref()
        .expect("the button's weapon")
}

#[test]
fn a_location_fire_button_locks_the_slot_and_attacks_the_position() {
    with_game(|list, ctx, own| {
        let shooter = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let position = [160.0, 100.0, 0.0];
        do_command_button_at_position(
            list,
            ctx,
            shooter,
            button(ctx, b"Command_FireAtPosition"),
            position,
            CommandSource::Script,
        )
        .unwrap();

        // `setWeaponLock(slot, LOCKED_TEMPORARILY)` chooses the PRIMARY
        // slot and locks it; `aiAttackPosition` then enters the attack.
        let set = &list.objects[shooter].weapon_set;
        assert_eq!(set.current, 0);
        assert_eq!(set.lock, WeaponLock::Temporarily);
        assert!(matches!(machine(list, shooter).state, AiStateId::Attack(_)));
        assert_eq!(machine(list, shooter).goal_position, position);
        assert_eq!(machine(list, shooter).goal_object, INVALID_ID);
        let attack = attack_state(list, shooter);
        assert_eq!(attack.goal, INVALID_ID);
        assert_eq!(attack.original_victim_pos, position);
        assert_eq!(attack.approach_move.goal_position, position);
        assert_eq!(weapon(list, shooter).max_shot_count, 2);
        assert_eq!(attack.stage, AttackStage::Approach);
    });
}

#[test]
fn the_attack_fires_the_button_s_two_shots_then_releases_the_temporary_lock() {
    with_game(|list, ctx, own| {
        let shooter = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        do_command_button_at_position(
            list,
            ctx,
            shooter,
            button(ctx, b"Command_FireAtPosition"),
            [160.0, 100.0, 0.0],
            CommandSource::Script,
        )
        .unwrap();

        // Each shot spends a round; the second empties the two-round clip,
        // and `Object::fireCurrentWeapon` releases the temporary lock when
        // the reload starts. `aiAttackPosition`'s two-shot limit ends the
        // attack on the next update.
        let mut saw_reload = false;
        let mut most_shots = 0;
        for _ in 0..100 {
            update_objects(list, ctx).unwrap();
            let w = weapon(list, shooter);
            most_shots = most_shots.max(2 - w.max_shot_count);
            if w.status == WeaponStatus::ReloadingClip {
                saw_reload = true;
                assert_eq!(
                    list.objects[shooter].weapon_set.lock,
                    WeaponLock::NotLocked,
                    "a reloaded clip releases the temporary lock"
                );
            }
            if matches!(machine(list, shooter).state, AiStateId::Idle) {
                break;
            }
        }
        assert_eq!(most_shots, 2, "the button fires at most its two shots");
        assert!(saw_reload, "the empty clip reloads");
        assert_eq!(weapon(list, shooter).ammo_in_clip, 2);
        assert_eq!(weapon(list, shooter).max_shot_count, 0);
        assert_eq!(list.objects[shooter].weapon_set.lock, WeaponLock::NotLocked);
        assert!(matches!(machine(list, shooter).state, AiStateId::Idle));
    });
}

#[test]
fn a_fire_button_without_an_ai_or_a_position_target_does_nothing() {
    with_game(|list, ctx, own| {
        let no_ai = spawn(list, ctx, b"NoAi", own, [100.0, 100.0, 0.0]);
        do_command_button_at_position(
            list,
            ctx,
            no_ai,
            button(ctx, b"Command_FireAtPosition"),
            [160.0, 100.0, 0.0],
            CommandSource::Script,
        )
        .unwrap();
        assert_eq!(list.objects[no_ai].weapon_set.lock, WeaponLock::NotLocked);
        assert!(ai_module(list, no_ai).is_none());

        let shooter = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        do_command_button_at_position(
            list,
            ctx,
            shooter,
            button(ctx, b"Command_FireAtObjectOnly"),
            [160.0, 100.0, 0.0],
            CommandSource::Script,
        )
        .unwrap();
        assert_eq!(list.objects[shooter].weapon_set.lock, WeaponLock::NotLocked);
        assert!(matches!(machine(list, shooter).state, AiStateId::Idle));
    });
}
