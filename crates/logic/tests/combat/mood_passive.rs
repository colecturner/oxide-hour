//! `AIUpdateInterface::getNextMoodTarget`'s passive computer branch: a
//! passive computer unit answers with its last non-healing damage source,
//! without vision, fog or attack filters, and does not fall back to the
//! closest enemy when that source is gone. An attacking unit whose
//! `NotWhileAttacking` bit is set returns nothing at all.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::DAMAGE_TYPE_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{attempt_damage, attempt_healing, BodyGlobals, DamageInfo};
use oxide_hour_logic::destroy::{destroy_object, process_destroy_list};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiState, AiStateId, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon Rifle
  AttackRange = 100.0
  PrimaryDamage = 10.0
End
Locomotor Legs
  Surfaces = GROUND
  Appearance = TWO_LEGS
End
Object Patrol
  KindOf = INFANTRY
  VisionRange = 10.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 666
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Bystander
  KindOf = INFANTRY
  CrushableLevel = 0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object PatrolGuard
  KindOf = INFANTRY
  CrusherLevel = 1
  VisionRange = 10.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes NotWhileAttacking
    MoodAttackCheckRate = 666
    Turret
      ControlledWeaponSlots = PRIMARY
      TurretTurnRate = 1800
    End
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object PatrolWatcher
  KindOf = INFANTRY
  CrusherLevel = 1
  VisionRange = 10.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 666
    Turret
      ControlledWeaponSlots = PRIMARY
      TurretTurnRate = 1800
    End
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// A neutral player, a human `Player_1` and a computer `Computer`, all
/// America, with the AI guard range modifier doubled so the patrol's
/// 10-unit vision reaches 20 units.
fn new_game() -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Computer", false)] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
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
    Game {
        data,
        players,
        teams,
    }
}

/// A game with a 41x41 flat map and its pathfinder and partition ready.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Computer)
        .expect("a computer player");
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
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
        force_idle_frames: 0,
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
    f(&mut list, &mut ctx, human, computer);
}

fn team(ctx: &NewObjectContext<'_>, player: usize) -> usize {
    ctx.players.players[player]
        .default_team
        .expect("a default team")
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

fn set_enemies(ctx: &mut NewObjectContext<'_>, a: usize, b: usize) {
    ctx.players.players[a]
        .relations
        .insert(b, Relationship::Enemies);
    ctx.players.players[b]
        .relations
        .insert(a, Relationship::Enemies);
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    pathfind::ai_module(list, object).expect("an AI module")
}

fn ai(list: &ObjectList, object: usize) -> &AiState {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

fn ai_mut(list: &mut ObjectList, object: usize) -> &mut AiState {
    let module = ai_module(list, object);
    match &mut list.objects[object].modules[module].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

/// The passive or normal branch runs on the next AI update.
fn set_next_check(list: &mut ObjectList, object: usize, offset: bool) {
    let state = ai_mut(list, object);
    state.next_mood_check_time = 0;
    state.randomly_offset_mood_check = offset;
}

fn attack_goal(list: &ObjectList, object: usize) -> Option<ObjectId> {
    match &ai(list, object).machine.as_ref()?.state {
        AiStateId::Attack(state) => Some(state.goal),
        _ => None,
    }
}

fn damage_type(name: &str) -> usize {
    DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a damage type")
}

fn damage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    target: usize,
    source: usize,
    amount: f32,
) {
    let info = DamageInfo {
        damage_type: damage_type("SMALL_ARMS"),
        death_type: 0,
        source: Some(source),
        amount,
        kill: false,
        status_type: 0,
    };
    attempt_damage(list, ctx, target, &info).unwrap();
}

fn body(list: &ObjectList, object: usize) -> &oxide_hour_logic::body::ActiveBody {
    let module = list.objects[object].body.expect("a body");
    match &list.objects[object].modules[module].state {
        ModuleState::ActiveBody(body) => body,
        _ => unreachable!("an active body"),
    }
}

#[test]
fn no_damage_acquires_nothing_and_the_check_time_advances() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let unit = spawn(
            list,
            ctx,
            b"Patrol",
            team(ctx, computer),
            [100.0, 100.0, 0.0],
        );
        let enemy = spawn(
            list,
            ctx,
            b"Bystander",
            team(ctx, human),
            [110.0, 100.0, 0.0],
        );
        ctx.frame = 1;
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        ai_mut(list, unit).attitude = -1;
        set_next_check(list, unit, false);

        update_objects(list, ctx).unwrap();

        assert!(attack_goal(list, unit).is_none());
        assert_eq!(
            oxide_hour_logic::contain::relationship(list, ctx, unit, enemy),
            Relationship::Enemies
        );
        let state = ai(list, unit);
        assert_eq!(state.next_mood_check_time, 21);
        assert!(!state.randomly_offset_mood_check);
    });
}

#[test]
fn a_random_mood_offset_is_consumed_once_and_bounded_by_half_the_rate() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let unit = spawn(
            list,
            ctx,
            b"Patrol",
            team(ctx, computer),
            [100.0, 100.0, 0.0],
        );
        spawn(
            list,
            ctx,
            b"Bystander",
            team(ctx, human),
            [110.0, 100.0, 0.0],
        );
        ctx.frame = 1;
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        ai_mut(list, unit).attitude = -1;
        set_next_check(list, unit, true);

        update_objects(list, ctx).unwrap();

        assert!(attack_goal(list, unit).is_none());
        let state = ai(list, unit);
        assert!(!state.randomly_offset_mood_check);
        assert!(
            (11..=31).contains(&state.next_mood_check_time),
            "{}",
            state.next_mood_check_time
        );
    });
}

#[test]
fn non_healing_damage_returns_its_source_outside_vision_and_enters_attack() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let unit = spawn(
            list,
            ctx,
            b"Patrol",
            team(ctx, computer),
            [100.0, 100.0, 0.0],
        );
        let source = spawn(
            list,
            ctx,
            b"Bystander",
            team(ctx, human),
            [150.0, 100.0, 0.0],
        );
        ctx.frame = 1;
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        damage(list, ctx, unit, source, 1.0);
        ai_mut(list, unit).attitude = -1;
        set_next_check(list, unit, false);

        let result = update_objects(list, ctx);
        assert!(result.is_ok(), "{result:?}");

        assert_eq!(attack_goal(list, unit), Some(list.objects[source].id));
        assert_eq!(ai(list, unit).next_mood_check_time, 21);
        assert!(!ai(list, unit).randomly_offset_mood_check);
    });
}

#[test]
fn healing_damage_falls_through_to_the_closest_enemy() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let unit = spawn(
            list,
            ctx,
            b"Patrol",
            team(ctx, computer),
            [100.0, 100.0, 0.0],
        );
        let close = spawn(
            list,
            ctx,
            b"Bystander",
            team(ctx, human),
            [110.0, 100.0, 0.0],
        );
        let healer = spawn(
            list,
            ctx,
            b"Bystander",
            team(ctx, human),
            [150.0, 100.0, 0.0],
        );
        ctx.frame = 1;
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        // Make the unit wounded, then leave healing as the last damage.
        damage(list, ctx, unit, healer, 20.0);
        attempt_healing(list, ctx, unit, 10.0, Some(healer)).unwrap();
        assert_eq!(
            DAMAGE_TYPE_NAMES[body(list, unit).last_damage_type],
            "HEALING"
        );
        ai_mut(list, unit).attitude = -1;
        set_next_check(list, unit, false);

        update_objects(list, ctx).unwrap();

        // The normal search sees the close enemy, not the distant healer.
        assert_eq!(attack_goal(list, unit), Some(list.objects[close].id));
        assert_ne!(attack_goal(list, unit), Some(list.objects[healer].id));
    });
}

#[test]
fn a_removed_damage_source_returns_none_and_never_falls_back() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let unit = spawn(
            list,
            ctx,
            b"Patrol",
            team(ctx, computer),
            [100.0, 100.0, 0.0],
        );
        let source = spawn(
            list,
            ctx,
            b"Bystander",
            team(ctx, human),
            [150.0, 100.0, 0.0],
        );
        // A live enemy in vision, which a fall-through would acquire.
        spawn(
            list,
            ctx,
            b"Bystander",
            team(ctx, human),
            [110.0, 100.0, 0.0],
        );
        ctx.frame = 1;
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        damage(list, ctx, unit, source, 1.0);
        let source_id = list.objects[source].id;
        destroy_object(list, ctx, source).unwrap();
        process_destroy_list(list, ctx).unwrap();
        assert!(list.find(source_id).is_none());
        ai_mut(list, unit).attitude = -1;
        set_next_check(list, unit, false);

        update_objects(list, ctx).unwrap();

        assert_eq!(ai(list, unit).next_mood_check_time, 21);
        assert!(attack_goal(list, unit).is_none());
    });
}

#[test]
fn a_non_passive_computer_still_searches_for_the_closest_enemy() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let unit = spawn(
            list,
            ctx,
            b"Patrol",
            team(ctx, computer),
            [100.0, 100.0, 0.0],
        );
        let enemy = spawn(
            list,
            ctx,
            b"Bystander",
            team(ctx, human),
            [110.0, 100.0, 0.0],
        );
        ctx.frame = 1;
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        set_next_check(list, unit, false);

        update_objects(list, ctx).unwrap();

        assert_eq!(attack_goal(list, unit), Some(list.objects[enemy].id));
    });
}

#[test]
fn a_human_unit_uses_the_normal_search_even_with_a_passive_attitude() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let unit = spawn(list, ctx, b"Patrol", team(ctx, human), [100.0, 100.0, 0.0]);
        let enemy = spawn(
            list,
            ctx,
            b"Bystander",
            team(ctx, computer),
            [110.0, 100.0, 0.0],
        );
        ctx.frame = 1;
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        // The search asks a human's unit for targets wholly out of the fog.
        list.partition.reveal_map_for_player_permanently(human);
        ai_mut(list, unit).attitude = -1;
        set_next_check(list, unit, false);

        update_objects(list, ctx).unwrap();

        assert_eq!(attack_goal(list, unit), Some(list.objects[enemy].id));
    });
}

/// Put a passive computer unit into `AI_ATTACK_OBJECT` against a distant
/// enemy through the real command path, so its first update pursues and asks
/// the mood for a target of opportunity. Then let another enemy wound it.
fn passive_unit_pursuing(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template: &[u8],
    human: usize,
    computer: usize,
) -> (usize, usize, usize) {
    use oxide_hour_logic::ai::attack::ai_attack_object_with_max_shots;
    use oxide_hour_logic::module::CommandSource;

    let unit = spawn(
        list,
        ctx,
        template,
        team(ctx, computer),
        [100.0, 100.0, 0.0],
    );
    let attacker = spawn(
        list,
        ctx,
        b"Bystander",
        team(ctx, human),
        [130.0, 100.0, 0.0],
    );
    let victim = spawn(
        list,
        ctx,
        b"Bystander",
        team(ctx, human),
        [250.0, 100.0, 0.0],
    );
    ctx.frame = 1;
    oxide_hour_logic::partition::update(list, ctx).unwrap();
    ai_mut(list, unit).attitude = -1;
    ai_attack_object_with_max_shots(
        list,
        ctx,
        unit,
        ai_module(list, unit),
        victim,
        i32::MAX,
        CommandSource::Script,
    )
    .unwrap();
    let AiStateId::Attack(attack) = &ai(list, unit).machine.as_ref().expect("a machine").state
    else {
        panic!("the ordered attack is entered");
    };
    // The distant victim leaves the attack in its first pursuit, whose
    // update asks the mood for a target of opportunity.
    assert_eq!(attack.stage, oxide_hour_logic::module::AttackStage::Pursue);
    damage(list, ctx, unit, attacker, 1.0);
    set_next_check(list, unit, false);
    (unit, attacker, victim)
}

#[test]
fn not_while_attacking_returns_none_before_the_passive_branch() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let (unit, attacker, victim) =
            passive_unit_pursuing(list, ctx, b"PatrolGuard", human, computer);

        update_objects(list, ctx).unwrap();

        // The original returns before advancing the mood timer or looking at
        // the last damage source, whatever `calledDuringIdle` says.
        assert_eq!(ai(list, unit).next_mood_check_time, 0);
        assert_eq!(attack_goal(list, unit), Some(list.objects[victim].id));
        let turret = ai(list, unit).turrets[0].as_ref().expect("a turret");
        assert_eq!(turret.target, list.objects[victim].id);
        assert_ne!(turret.target, list.objects[attacker].id);
    });
}

#[test]
fn without_the_bit_a_pursuing_passive_unit_takes_the_last_damage_source() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let (unit, attacker, victim) =
            passive_unit_pursuing(list, ctx, b"PatrolWatcher", human, computer);

        update_objects(list, ctx).unwrap();

        // The same pursuit, with the bit clear, reaches the passive branch:
        // the timer advances and the attacker becomes the turret's target,
        // while the ordered attack keeps its victim.
        assert_eq!(ai(list, unit).next_mood_check_time, 21);
        assert_eq!(attack_goal(list, unit), Some(list.objects[victim].id));
        let turret = ai(list, unit).turrets[0].as_ref().expect("a turret");
        assert_eq!(turret.target, list.objects[attacker].id);
    });
}

/// A turret fires through its own `TURRETAI_FIRE`, an
/// `AIAttackFireWeaponState` whose `onEnter` gives a team that attacks in
/// common the turret's target when the team has none
/// (`reference/ea-AIStates.cpp:5161-5185`, `TurretAI.cpp:101`). The main
/// attack of a turreted unit never leaves its aim state, so the turret is
/// what sets the team's target (00-03-45, frame 5870, where a new
/// teammate's turret takes the target a dead member's turret had set).
#[test]
fn a_turret_that_fires_gives_its_common_attack_team_the_target() {
    use oxide_hour_logic::ai::attack::ai_attack_object_with_max_shots;
    use oxide_hour_logic::module::CommandSource;

    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let own_team = team(ctx, computer);
        let prototype = ctx.teams.teams[own_team].prototype;
        ctx.teams.prototypes[prototype]
            .template
            .attack_common_target = true;
        let unit = spawn(list, ctx, b"PatrolWatcher", own_team, [100.0, 100.0, 0.0]);
        let victim = spawn(
            list,
            ctx,
            b"Bystander",
            team(ctx, human),
            [150.0, 100.0, 0.0],
        );
        ctx.frame = 1;
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        ai_attack_object_with_max_shots(
            list,
            ctx,
            unit,
            ai_module(list, unit),
            victim,
            i32::MAX,
            CommandSource::Ai,
        )
        .unwrap();
        assert_eq!(ctx.teams.teams[own_team].common_attack_target, INVALID_ID);

        for frame in 2..30 {
            ctx.frame = frame;
            update_objects(list, ctx).unwrap();
            let turret = ai(list, unit).turrets[0].as_ref().expect("a turret");
            if turret.state == oxide_hour_logic::module::TurretState::Fire {
                break;
            }
        }
        let turret = ai(list, unit).turrets[0].as_ref().expect("a turret");
        assert_eq!(turret.state, oxide_hour_logic::module::TurretState::Fire);
        assert_eq!(
            ctx.teams.teams[own_team].common_attack_target, list.objects[victim].id,
            "the turret's fire state sets the team's target"
        );
    });
}
