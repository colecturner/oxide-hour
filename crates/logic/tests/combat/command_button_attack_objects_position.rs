//! `Object::doCommandButtonAtObject`'s `FIRE_WEAPON` branch: a button that
//! needs an enemy object either attacks the object, or, with
//! `ATTACK_OBJECTS_POSITION`, attacks the object's position instead. The
//! weapon lock is taken before either order; an object that fails
//! `CommandButton::isValidObjectTarget` does nothing. Object.cpp,
//! ControlBar.cpp.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::command_button::do_command_button_at_object;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiState, AiStateId, AttackStage, CommandSource, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::weapon::{Weapon, WeaponLock};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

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
  DelayBetweenShots = 30
End
CommandButton Command_FireAtObjectPosition
  Command = FIRE_WEAPON
  Options = NEED_TARGET_ENEMY_OBJECT ATTACK_OBJECTS_POSITION
  WeaponSlot = PRIMARY
  MaxShotsToFire = 1
End
CommandButton Command_FireAtObject
  Command = FIRE_WEAPON
  Options = NEED_TARGET_ENEMY_OBJECT
  WeaponSlot = PRIMARY
  MaxShotsToFire = 1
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
Object Target
  KindOf = VEHICLE
  VisionRange = 200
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
    for name in ["", "Player_1", "Player_2"] {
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

/// A flat 300 by 300 map, a neutral player 0 and `Player_1` (1) and
/// `Player_2` (2) enemies.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let (own, enemy, neutral) = (1, 2, 0);
    players.players[own]
        .relations
        .insert(enemy, Relationship::Enemies);
    players.players[enemy]
        .relations
        .insert(own, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 300,
        height: 300,
        data: vec![0; 300 * 300],
        boundaries: vec![(299, 299)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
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
    f(&mut list, &mut ctx, own, enemy, neutral);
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn machine(list: &ObjectList, object: usize) -> &oxide_hour_logic::module::AiMachine {
    match &list.objects[object].modules[ai_module(list, object)].state {
        ModuleState::Ai(ai) => ai.machine.as_ref().expect("a machine"),
        _ => unreachable!("an AI module"),
    }
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    match &list.objects[object].modules[ai_module(list, object)].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

fn attack_state(list: &ObjectList, object: usize) -> &oxide_hour_logic::module::AttackState {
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
fn an_attack_objects_position_button_attacks_the_targets_position() {
    with_game(|list, ctx, own, enemy, _neutral| {
        let shooter = spawn(list, ctx, b"Shooter", own, [20.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"Target", enemy, [200.0, 100.0, 0.0]);
        let target_position = list.objects[target].position;
        partition::update(list, ctx).unwrap();
        do_command_button_at_object(
            list,
            ctx,
            shooter,
            button(ctx, b"Command_FireAtObjectPosition"),
            target,
            CommandSource::Script,
        )
        .unwrap();

        // `setWeaponLock(PRIMARY, LOCKED_TEMPORARILY)` is taken before the
        // order; `privateAttackPosition` then sets the goal position,
        // clears the goal object and starts the position attack.
        let set = &list.objects[shooter].weapon_set;
        assert_eq!(set.current, 0);
        assert_eq!(set.lock, WeaponLock::Temporarily);
        assert!(matches!(machine(list, shooter).state, AiStateId::Attack(_)));
        assert_eq!(machine(list, shooter).goal_object, INVALID_ID);
        assert_eq!(machine(list, shooter).goal_position, target_position);
        let attack = attack_state(list, shooter);
        assert_eq!(attack.goal, INVALID_ID);
        assert_eq!(attack.original_victim_pos, target_position);
        assert_eq!(attack.approach_move.goal_position, target_position);
        assert_eq!(attack.stage, AttackStage::Approach);
        assert_eq!(weapon(list, shooter).max_shot_count, 1);
        // The object supplied only a place: no victim is kept.
        assert_eq!(ai_state(list, shooter).current_victim, INVALID_ID);
        assert_eq!(ai_state(list, shooter).requested_victim, INVALID_ID);
    });
}

#[test]
fn a_fire_button_without_attack_objects_position_keeps_the_object_victim() {
    with_game(|list, ctx, own, enemy, _neutral| {
        let shooter = spawn(list, ctx, b"Shooter", own, [20.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"Target", enemy, [200.0, 100.0, 0.0]);
        let target_id = list.objects[target].id;
        let target_position = list.objects[target].position;
        partition::update(list, ctx).unwrap();
        do_command_button_at_object(
            list,
            ctx,
            shooter,
            button(ctx, b"Command_FireAtObject"),
            target,
            CommandSource::Script,
        )
        .unwrap();

        // Without the option the same button takes the lock and calls
        // `aiAttackObject`, so the attack state keeps the object as its
        // goal and its first position.
        let set = &list.objects[shooter].weapon_set;
        assert_eq!(set.current, 0);
        assert_eq!(set.lock, WeaponLock::Temporarily);
        let attack = attack_state(list, shooter);
        assert_eq!(attack.goal, target_id);
        assert_eq!(attack.original_victim_pos, target_position);
        // Out of range, the object attack heads for the victim.
        assert_eq!(attack.stage, AttackStage::Approach);
        assert_eq!(weapon(list, shooter).max_shot_count, 1);
    });
}

#[test]
fn a_target_that_fails_the_relationship_check_does_nothing() {
    with_game(|list, ctx, own, _enemy, neutral| {
        let shooter = spawn(list, ctx, b"Shooter", own, [20.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"Target", neutral, [200.0, 100.0, 0.0]);
        assert_eq!(
            oxide_hour_logic::contain::relationship(list, ctx, shooter, target),
            Relationship::Neutral
        );
        partition::update(list, ctx).unwrap();
        do_command_button_at_object(
            list,
            ctx,
            shooter,
            button(ctx, b"Command_FireAtObjectPosition"),
            target,
            CommandSource::Script,
        )
        .unwrap();

        // `isValidObjectTarget` rejects a neutral for a
        // NEED_TARGET_ENEMY_OBJECT button before the lock, so the position
        // attack is never reached.
        assert_eq!(list.objects[shooter].weapon_set.lock, WeaponLock::NotLocked);
        assert!(!matches!(
            machine(list, shooter).state,
            AiStateId::Attack(_)
        ));
        assert_eq!(machine(list, shooter).goal_object, INVALID_ID);
    });
}
