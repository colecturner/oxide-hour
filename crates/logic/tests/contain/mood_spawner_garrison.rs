//! `Object::isAbleToAttack`'s spawner branch, `WeaponSet::
//! getAbleToUseWeaponAgainstTarget`'s (which asks each slave about the
//! target), and `WeaponTemplate::estimateWeaponTemplateDamage`'s
//! occupied-garrison case: a spawner is able to attack when any of its
//! live slaves is, and a surrender or clear-building weapon values an
//! occupied non-immune garrison at one, but falls through to the armor
//! estimate when the garrison is immune.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::weapon::WeaponTemplate;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::mood;
use iron_dunes_logic::ai::moving::ai_enter;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectId, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Armor BunkerArmor
  Armor = Default 100%
  Armor = SURRENDER 50%
End
Weapon Rifle
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DeathType = NORMAL
End
Weapon SurrenderRifle
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DamageType = SURRENDER
  DeathType = NORMAL
End
Weapon ClearRifle
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DamageType = SMALL_ARMS
  DeathType = NORMAL
  AllowAttackGarrisonedBldgs = Yes
End
Weapon AntiAirRifle
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DeathType = NORMAL
  AntiGround = No
  AntiAirborneVehicle = Yes
End
Locomotor Legs
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object Spawner
  KindOf = STRUCTURE IMMOBILE SPAWNS_ARE_THE_WEAPONS
  VisionRange = 200.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = QueueProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
    ExitDelay = 0
    InitialBurst = 1
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = RifleSlave
    InitialBurst = 1
    ExitByBudding = Yes
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 1
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object UnarmedSpawner
  KindOf = STRUCTURE IMMOBILE SPAWNS_ARE_THE_WEAPONS
  VisionRange = 200.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = QueueProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
    ExitDelay = 0
    InitialBurst = 1
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = UnarmedSlave
    InitialBurst = 1
    ExitByBudding = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object RifleSlave
  KindOf = INFANTRY
  VisionRange = 100.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
End
Object UnarmedSlave
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
End
Object AntiAirSlave
  KindOf = INFANTRY IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY AntiAirRifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
End
Object ImmobileRifleSlave
  KindOf = INFANTRY IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
End
Object Target
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  ArmorSet
    Armor = BunkerArmor
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 4
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
    ImmuneToClearBuildingAttacks = No
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20.0
  GeometryHeight = 20.0
End
Object Shelter
  KindOf = STRUCTURE IMMOBILE
  ArmorSet
    Armor = BunkerArmor
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 4
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
    ImmuneToClearBuildingAttacks = Yes
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20.0
  GeometryHeight = 20.0
End
Object Tower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20.0
  GeometryHeight = 20.0
End
Object Rifleman
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
  End
  Locomotor = SET_NORMAL Legs
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
  GeometryHeight = 8.0
End
Object Gunner
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
  GeometryHeight = 8.0
End
Object Source
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    // A mood's range is vision times this modifier; the game data's is 0.
    data.ai_data.guard_outer_modifier_ai = 2.0;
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
    let human = players
        .players
        .iter()
        .position(|p| p.name == b"Human")
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.name == b"Computer")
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, computer);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn weapon<'a>(ctx: &'a NewObjectContext<'_>, name: &[u8]) -> &'a WeaponTemplate {
    ctx.weapons
        .templates
        .iter()
        .find(|w| w.name.eq_ignore_ascii_case(name))
        .expect("a weapon")
}

fn run(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frames: usize) {
    for _ in 0..frames {
        update_objects(list, ctx).unwrap();
    }
}

fn spawn_ids(list: &ObjectList, object: usize) -> Vec<ObjectId> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Spawn(spawn) => Some(spawn.spawn_ids.clone()),
            _ => None,
        })
        .expect("a SpawnBehavior")
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

/// Order a rider into the garrison through `AIEnterState`, as a player or
/// script order does; `update_enter_move` then calls the container's
/// `addToContain`/`onContaining` path.
fn enter_garrison(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    building: usize,
    rider: usize,
) {
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    let module = ai_module(list, rider);
    ai_enter(list, ctx, rider, module, building, CommandSource::Script).unwrap();
    for _ in 0..600 {
        update_objects(list, ctx).unwrap();
        if list.objects[rider].contained_by == Some(building) {
            return;
        }
    }
    panic!("the rider did not enter the garrison");
}

#[test]
fn a_spawner_attacks_when_a_live_slave_can_and_not_when_none_can() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let spawner = spawn(list, ctx, b"Spawner", human_team, [100.0, 100.0, 0.0]);
        let unarmed = spawn(
            list,
            ctx,
            b"UnarmedSpawner",
            computer_team,
            [200.0, 100.0, 0.0],
        );

        // The first check only stores the replacement times; the next
        // half-second check makes each slave.
        run(list, ctx, 20);
        assert_eq!(spawn_ids(list, spawner).len(), 1);
        assert_eq!(spawn_ids(list, unarmed).len(), 1);

        assert!(mood::is_able_to_attack(list, ctx, spawner).unwrap());
        assert!(!mood::is_able_to_attack(list, ctx, unarmed).unwrap());
    });
}

#[test]
fn a_weaponless_spawner_uses_its_slave_for_the_weapon_query_without_stopping() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        ctx.players.players[human]
            .relations
            .insert(computer, Relationship::Enemies);
        ctx.players.players[computer]
            .relations
            .insert(human, Relationship::Enemies);
        let spawner = spawn(list, ctx, b"Spawner", computer_team, [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"Target", human_team, [110.0, 100.0, 0.0]);
        // A produced slave, attached as the real spawn does.
        let slave = spawn(list, ctx, b"RifleSlave", computer_team, [100.0, 100.0, 0.0]);
        let slave_id = list.objects[slave].id;
        let module = list.objects[spawner]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Spawn(_)))
            .expect("a SpawnBehavior");
        match &mut list.objects[spawner].modules[module].state {
            ModuleState::Spawn(spawn) => spawn.spawn_ids.push(slave_id),
            _ => unreachable!("a SpawnBehavior"),
        }

        // A weaponless spawner has no weapon of its own: only its live
        // slave's rifle makes the weapon-against-target check true.
        assert!(mood::is_able_to_attack(list, ctx, spawner).unwrap());
        assert!(mood::is_able_to_attack_specific_object(
            list,
            ctx,
            spawner,
            target,
            CommandSource::Ai
        )
        .unwrap());
        // The AI's mood scan runs the same filters without stopping.
        ctx.frame = 1;
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(!list.objects[target].effectively_dead);
    });
}

#[test]
fn a_spawner_weapon_query_asks_each_slave_about_the_target() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        ctx.players.players[human]
            .relations
            .insert(computer, Relationship::Enemies);
        ctx.players.players[computer]
            .relations
            .insert(human, Relationship::Enemies);
        let spawner = spawn(list, ctx, b"Spawner", computer_team, [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"Target", human_team, [110.0, 100.0, 0.0]);
        // An anti-air-only immobile slave has a weapon and is able to
        // attack, but that weapon cannot shoot this ground target.
        let slave = spawn(
            list,
            ctx,
            b"AntiAirSlave",
            computer_team,
            [100.0, 100.0, 0.0],
        );
        let slave_id = list.objects[slave].id;
        let module = list.objects[spawner]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Spawn(_)))
            .expect("a SpawnBehavior");
        match &mut list.objects[spawner].modules[module].state {
            ModuleState::Spawn(spawn) => spawn.spawn_ids.push(slave_id),
            _ => unreachable!("a SpawnBehavior"),
        }

        // `canAnySlavesAttack` says yes, but
        // `getCanAnySlavesUseWeaponAgainstTarget` asks the slave itself
        // and finds its anti-air weapon cannot hit this target.
        assert!(mood::is_able_to_attack(list, ctx, slave).unwrap());
        assert!(mood::is_able_to_attack(list, ctx, spawner).unwrap());
        assert!(!mood::is_able_to_attack_specific_object(
            list,
            ctx,
            spawner,
            target,
            CommandSource::Ai
        )
        .unwrap());
    });
}

#[test]
fn a_spawner_does_not_acquire_a_target_only_a_slave_could_reach() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        ctx.players.players[human]
            .relations
            .insert(computer, Relationship::Enemies);
        ctx.players.players[computer]
            .relations
            .insert(human, Relationship::Enemies);
        let spawner = spawn(list, ctx, b"Spawner", computer_team, [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"Target", human_team, [400.0, 100.0, 0.0]);
        // A mobile rifle slave is able to attack and could hit only after
        // moving: `ATTACKRESULT_POSSIBLE_AFTER_MOVING`, which the original's
        // spawner branch does not accept.
        let slave = spawn(list, ctx, b"RifleSlave", computer_team, [100.0, 100.0, 0.0]);
        let slave_id = list.objects[slave].id;
        let module = list.objects[spawner]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Spawn(_)))
            .expect("a SpawnBehavior");
        match &mut list.objects[spawner].modules[module].state {
            ModuleState::Spawn(spawn) => spawn.spawn_ids.push(slave_id),
            _ => unreachable!("a SpawnBehavior"),
        }

        assert!(mood::is_able_to_attack(list, ctx, slave).unwrap());
        assert!(!mood::is_able_to_attack_specific_object(
            list,
            ctx,
            spawner,
            target,
            CommandSource::Ai
        )
        .unwrap());
    });
}

#[test]
fn a_spawner_weapon_query_stops_at_the_first_slave_that_would_have_to_move() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        ctx.players.players[human]
            .relations
            .insert(computer, Relationship::Enemies);
        ctx.players.players[computer]
            .relations
            .insert(human, Relationship::Enemies);
        let spawner = spawn(list, ctx, b"Spawner", computer_team, [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"Target", human_team, [110.0, 100.0, 0.0]);
        // The slave listed first could hit only after moving; the original
        // returns that result at once and does not ask the second, in-range
        // slave.
        let far = spawn(list, ctx, b"RifleSlave", computer_team, [400.0, 100.0, 0.0]);
        let near = spawn(
            list,
            ctx,
            b"ImmobileRifleSlave",
            computer_team,
            [100.0, 100.0, 0.0],
        );
        let (far, near) = (list.objects[far].id, list.objects[near].id);
        let module = list.objects[spawner]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Spawn(_)))
            .expect("a SpawnBehavior");
        match &mut list.objects[spawner].modules[module].state {
            ModuleState::Spawn(spawn) => spawn.spawn_ids.extend([far, near]),
            _ => unreachable!("a SpawnBehavior"),
        }

        assert!(!mood::is_able_to_attack_specific_object(
            list,
            ctx,
            spawner,
            target,
            CommandSource::Ai
        )
        .unwrap());
    });
}

#[test]
fn an_occupied_non_immune_garrison_is_worth_one_to_surrender_and_clear_weapons() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let source = spawn(list, ctx, b"Source", human_team, [100.0, 100.0, 0.0]);
        let bunker = spawn(list, ctx, b"Bunker", computer_team, [150.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Rifleman", computer_team, [150.0, 100.0, 0.0]);
        enter_garrison(list, ctx, bunker, rider);
        // A non-garrisonable structure has no occupied garrison to clear.
        let tower = spawn(list, ctx, b"Tower", computer_team, [250.0, 100.0, 0.0]);

        let surrender = weapon(ctx, b"SurrenderRifle");
        assert_eq!(
            mood::estimate_weapon_damage(list, ctx, source, bunker, surrender).unwrap(),
            1.0
        );
        let clear = weapon(ctx, b"ClearRifle");
        assert_eq!(
            mood::estimate_weapon_damage(list, ctx, source, bunker, clear).unwrap(),
            1.0
        );
        // The clear weapon falls through to the ordinary body estimate.
        assert_eq!(
            mood::estimate_weapon_damage(list, ctx, source, tower, clear).unwrap(),
            10.0
        );
    });
}

#[test]
fn an_occupied_immune_garrison_falls_through_to_the_armor_estimate() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let source = spawn(list, ctx, b"Source", human_team, [100.0, 100.0, 0.0]);
        let shelter = spawn(list, ctx, b"Shelter", computer_team, [150.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Rifleman", computer_team, [150.0, 100.0, 0.0]);
        enter_garrison(list, ctx, shelter, rider);

        let surrender = weapon(ctx, b"SurrenderRifle");
        assert_eq!(
            mood::estimate_weapon_damage(list, ctx, source, shelter, surrender).unwrap(),
            5.0
        );
    });
}

fn is_attacking(list: &ObjectList, object: usize) -> bool {
    let ModuleState::Ai(state) = &list.objects[object].modules[ai_module(list, object)].state
    else {
        unreachable!("an AI module")
    };
    matches!(
        state.machine.as_ref().map(|m| &m.state),
        Some(AiStateId::Attack(_))
    )
}

/// `AIGroup::groupAttackPosition` orders a garrison's riders to fire at the
/// ground too, each one that the position form of
/// `WeaponSet::getAbleToUseWeaponAgainstTarget` allows: a rider is like a
/// turret, so the position must be within its current weapon's range
/// (`ea-WeaponSet.cpp:574-650`). The Golden replay's garrisons took such an
/// order at frame 22907.
#[test]
fn a_garrisons_riders_fire_at_a_ground_position_only_in_range() {
    with_game(|list, ctx, human, _computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Bunker", team, [150.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Gunner", team, [150.0, 100.0, 0.0]);
        enter_garrison(list, ctx, bunker, rider);
        let at = list.objects[rider].position;

        let far = [at[0] + 300.0, at[1], 0.0];
        assert!(!mood::is_able_to_use_weapon_against_position(list, ctx, rider, far).unwrap());
        iron_dunes_logic::ai::group::group_attack_position(
            list,
            ctx,
            &[bunker],
            Some(far),
            1,
            CommandSource::Player,
        )
        .unwrap();
        assert!(
            !is_attacking(list, rider),
            "out of range, the rider is not ordered"
        );

        let near = [at[0] + 50.0, at[1], 0.0];
        assert!(mood::is_able_to_use_weapon_against_position(list, ctx, rider, near).unwrap());
        iron_dunes_logic::ai::group::group_attack_position(
            list,
            ctx,
            &[bunker],
            Some(near),
            1,
            CommandSource::Player,
        )
        .unwrap();
        assert!(
            is_attacking(list, rider),
            "in range, the rider fires at the ground"
        );
    });
}
