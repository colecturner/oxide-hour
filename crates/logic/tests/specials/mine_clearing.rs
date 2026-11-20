// `MinefieldBehavior::onCollide`'s mine-clearing immunity: a unit
// attacking with an anti-mine weapon and a goal object gains (or
// refreshes) immunity instead of detonating the mine. A unit attacking
// without an anti-mine weapon, or without a goal object, still detonates.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::attack::ai_attack_object_with_max_shots;
use oxide_hour_logic::body::{self, BodyGlobals};
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::minefield::{Minefield, MinefieldGlobals};
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::update::UPDATE_SLEEP_FOREVER;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionChina
  Side = China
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
Weapon TestMineBlast
  PrimaryDamage = 0.0
  DamageType = EXPLOSION
  DeathType = NORMAL
  ClipSize = 0
End
Weapon WorkerMineDisarmingWeapon
  PrimaryDamage = 1.0
  AttackRange = 5.0
  DamageType = DISARM
  DeathType = NORMAL
  DelayBetweenShots = 0
  ClipSize = 1
  AntiGround = No
  AntiMine = Yes
  ContinueAttackRange = 100
End
Weapon TestRifle
  AttackRange = 500.0
  PrimaryDamage = 1.0
  DamageType = EXPLOSION
  DeathType = NORMAL
  DelayBetweenShots = 10
End
Object ChinaStandardMine
  KindOf = STICK_TO_TERRAIN_SLOPE IMMOBILE MINE NO_HEAL_ICON
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = MinefieldBehavior ModuleTag_Mines
    DetonationWeapon = TestMineBlast
    DetonatedBy = ENEMIES NEUTRAL
    RepeatDetonateMoveThresh = 5.0
    NumVirtualMines = 8
    Regenerates = Yes
    StopsRegenAfterCreatorDies = Yes
    DegenPercentPerSecondAfterCreatorDies = 3.33%
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 30.0
  GeometryHeight = 1.0
  GeometryIsSmall = No
End
Object MineClearer
  KindOf = INFANTRY
  VisionRange = 100.0
  WeaponSet
    Weapon = PRIMARY WorkerMineDisarmingWeapon
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 10.0
End
Object Attacker
  KindOf = INFANTRY
  VisionRange = 100.0
  WeaponSet
    Weapon = PRIMARY TestRifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 10.0
End
Object Decoy
  KindOf = IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 10.0
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true)] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionChina".into()),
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
    // The mine's owner (the human) sees player 0 as an enemy.
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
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
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 5,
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
    f(&mut list, &mut ctx);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn minefield_module(list: &ObjectList, mine: usize) -> usize {
    list.objects[mine]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Minefield(_)))
        .expect("a MinefieldBehavior")
}

fn minefield(list: &ObjectList, mine: usize) -> &Minefield {
    match &list.objects[mine].modules[minefield_module(list, mine)].state {
        ModuleState::Minefield(m) => m,
        _ => unreachable!("a MinefieldBehavior"),
    }
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AIUpdateInterface")
}

/// The mine on the human team and an enemy unit, overlapping.
fn spawn_pair(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    unit: &[u8],
) -> (usize, usize) {
    let mine_team = ctx.players.players[1].default_team.unwrap();
    let enemy_team = ctx.players.players[0].default_team.unwrap();
    // The unit is registered first, so the mine's cells are updated before
    // the unit's collision search in the next partition update, as when a
    // mine is made during a later frame than the unit that walks onto it.
    let worker = new_object(list, ctx, template(ctx, unit), Some(enemy_team), 0).unwrap();
    set_position(list, ctx, worker, [100.0, 100.0, 0.0]).unwrap();
    let mine = new_object(
        list,
        ctx,
        template(ctx, b"ChinaStandardMine"),
        Some(mine_team),
        0,
    )
    .unwrap();
    set_position(list, ctx, mine, [100.0, 100.0, 0.0]).unwrap();
    (mine, worker)
}

#[test]
fn an_anti_mine_attacker_clearing_with_a_goal_gets_immunity() {
    with_game(|list, ctx| {
        let (mine, worker) = spawn_pair(list, ctx, b"MineClearer");
        let module = ai_module(list, worker);
        ai_attack_object_with_max_shots(
            list,
            ctx,
            worker,
            module,
            mine,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        assert_ne!(list.objects[worker].status & status_bit("IS_ATTACKING"), 0);

        partition::update(list, ctx).unwrap();

        let field = minefield(list, mine);
        assert_eq!(field.virtual_mines_remaining, 8);
        let worker_id = list.objects[worker].id;
        assert!(field
            .immunes
            .iter()
            .any(|&(id, time)| id == worker_id && time == ctx.frame));
        let mine_module = minefield_module(list, mine);
        let wake = list.objects[mine].modules[mine_module]
            .update
            .as_ref()
            .expect("an update module")
            .next_call_frame();
        assert_ne!(wake, UPDATE_SLEEP_FOREVER);
        assert!(!list.objects[mine].effectively_dead);
    });
}

#[test]
fn an_attacker_without_anti_mine_detonates_the_mine() {
    with_game(|list, ctx| {
        let (mine, worker) = spawn_pair(list, ctx, b"Attacker");
        let decoy = new_object(list, ctx, template(ctx, b"Decoy"), None, 0).unwrap();
        set_position(list, ctx, decoy, [300.0, 300.0, 0.0]).unwrap();
        let module = ai_module(list, worker);
        ai_attack_object_with_max_shots(
            list,
            ctx,
            worker,
            module,
            decoy,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        assert_ne!(list.objects[worker].status & status_bit("IS_ATTACKING"), 0);
        partition::update(list, ctx).unwrap();
        let field = minefield(list, mine);
        assert_eq!(field.virtual_mines_remaining, 7);
        assert_eq!(body::health(&list.objects[mine]), 87.5);
        assert!(field.immunes.iter().all(|&(id, _)| id == INVALID_ID));
    });
}

#[test]
fn an_anti_mine_attacker_without_a_goal_detonates_the_mine() {
    with_game(|list, ctx| {
        let (mine, worker) = spawn_pair(list, ctx, b"MineClearer");
        let ModuleState::Ai(ai) = &list.objects[worker].modules[ai_module(list, worker)].state
        else {
            unreachable!("an AIUpdateInterface");
        };
        assert_eq!(ai.machine.as_ref().unwrap().goal_object, INVALID_ID);
        list.objects[worker].status |= status_bit("IS_ATTACKING");

        partition::update(list, ctx).unwrap();

        let field = minefield(list, mine);
        assert_eq!(field.virtual_mines_remaining, 7);
        assert_eq!(body::health(&list.objects[mine]), 87.5);
        assert!(field.immunes.iter().all(|&(id, _)| id == INVALID_ID));
    });
}

#[test]
fn an_immune_worker_refreshes_its_time_without_a_duplicate() {
    with_game(|list, ctx| {
        let (mine, worker) = spawn_pair(list, ctx, b"MineClearer");
        let module = ai_module(list, worker);
        ai_attack_object_with_max_shots(
            list,
            ctx,
            worker,
            module,
            mine,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        partition::update(list, ctx).unwrap();
        let worker_id = list.objects[worker].id;
        let first = minefield(list, mine)
            .immunes
            .iter()
            .position(|&(id, _)| id == worker_id)
            .expect("the immunity");

        ctx.frame += 1;
        partition::update(list, ctx).unwrap();

        let field = minefield(list, mine);
        assert_eq!(field.virtual_mines_remaining, 8);
        assert_eq!(field.immunes[first], (worker_id, ctx.frame));
        assert_eq!(
            field
                .immunes
                .iter()
                .filter(|&&(id, _)| id == worker_id)
                .count(),
            1
        );
        assert!(field
            .immunes
            .iter()
            .filter(|&&(id, _)| id != worker_id)
            .all(|&(id, _)| id == INVALID_ID));
    });
}

/// `ActiveBody::attemptDamage` reads `m_currentHealth` and `m_prevHealth`
/// again after the damage modules (`ea-ActiveBody.cpp:610-673`). A
/// regenerating mine hit for more than its health loses every virtual mine,
/// and its `MinefieldBehavior::onDamage` raises it back to `MIN_HEALTH`
/// (`ea-MinefieldBehavior.cpp:496-503`), so the death check finds it alive.
#[test]
fn a_regenerating_mine_hit_past_zero_survives_at_its_minimum_health() {
    with_game(|list, ctx| {
        let mine_team = ctx.players.players[1].default_team.unwrap();
        let mine = new_object(
            list,
            ctx,
            template(ctx, b"ChinaStandardMine"),
            Some(mine_team),
            0,
        )
        .unwrap();
        set_position(list, ctx, mine, [300.0, 300.0, 0.0]).unwrap();
        let name = |names: &[&str], wanted: &str| {
            names
                .iter()
                .position(|&n| n == wanted)
                .expect("a known name")
        };
        let info = body::DamageInfo {
            damage_type: name(&oxide_hour_data::armor::DAMAGE_TYPE_NAMES, "EXPLOSION"),
            death_type: name(&oxide_hour_data::armor::DEATH_NAMES, "NORMAL"),
            source: None,
            amount: 250.0,
            kill: false,
            status_type: 0,
        };
        body::attempt_damage(list, ctx, mine, &info).unwrap();
        assert_eq!(minefield(list, mine).virtual_mines_remaining, 0);
        assert_eq!(body::health(&list.objects[mine]), 0.1);
        assert!(!list.objects[mine].effectively_dead, "the mine is not dead");
        assert_eq!(
            list.objects[mine].status & oxide_hour_logic::object::OBJECT_STATUS_DESTROYED,
            0,
            "its DestroyDie did not run"
        );
    });
}
