// `DAMAGE_KILL_GARRISONED`: a clear-building weapon kills the riders it can,
// in contained order, without taking the building's health; an immune or
// empty garrison loses nobody.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
use iron_dunes_logic::ai::moving::ai_enter;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::{attempt_damage, estimate_damage, health, BodyGlobals, DamageInfo};
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::properties::DISABLED_HELD;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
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
Weapon ClearWeapon
  AttackRange = 500.0
  PrimaryDamage = 2.9
  DamageType = KILL_GARRISONED
  DeathType = NORMAL
  DelayBetweenShots = 10
End
Object Clearer
  KindOf = INFANTRY CAN_ATTACK
  IsTrainable = Yes
  ExperienceValue = 5 5 5 5
  ExperienceRequired = 0 100 200 400
  VisionRange = 200
  WeaponSet
    Weapon = PRIMARY ClearWeapon
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = No
    MoodAttackCheckRate = 1
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 4
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object Shelter
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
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
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object Rifleman
  KindOf = INFANTRY
  TransportSlotCount = 1
  ExperienceValue = 5 5 5 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Locomotor = SET_NORMAL Legs
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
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
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

/// Order every rider into the garrison through `AIEnterState`, as a player
/// or script order does; `update_enter_move` then calls the container's
/// `addToContain`/`onContaining` path.
fn enter_garrison(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    building: usize,
    riders: &[usize],
) {
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    for &rider in riders {
        let module = ai_module(list, rider);
        ai_enter(list, ctx, rider, module, building, CommandSource::Script).unwrap();
    }
    for _ in 0..600 {
        update_objects(list, ctx).unwrap();
        if riders
            .iter()
            .all(|&rider| list.objects[rider].contained_by == Some(building))
        {
            return;
        }
    }
    let inside: Vec<bool> = riders
        .iter()
        .map(|&rider| list.objects[rider].contained_by == Some(building))
        .collect();
    panic!("riders did not enter the garrison: {inside:?}");
}

/// The garrison's contained list: the order `DAMAGE_KILL_GARRISONED` walks.
fn contained_riders(list: &ObjectList, building: usize) -> Vec<usize> {
    let ModuleState::Garrison(state) = &list.objects[building]
        .modules
        .iter()
        .find(|m| matches!(m.state, ModuleState::Garrison(_)))
        .expect("a garrison")
        .state
    else {
        unreachable!("a garrison");
    };
    state.contain.contained.clone()
}

/// `GarrisonContain::onContaining`: held, with the garrisoned weapon bonus,
/// while the building can attack.
fn assert_garrisoned(list: &ObjectList, building: usize, rider: usize) {
    assert_eq!(list.objects[rider].contained_by, Some(building));
    assert_ne!(
        list.objects[rider].disabled_mask & (1 << DISABLED_HELD),
        0,
        "a garrisoned rider is DISABLED_HELD"
    );
    assert_ne!(
        list.objects[rider].weapon_bonus_condition & (1 << 0),
        0,
        "WEAPONBONUSCONDITION_GARRISONED"
    );
    assert_ne!(
        list.objects[building].status & status_bit("CAN_ATTACK"),
        0,
        "a garrison holding someone can attack"
    );
}

fn damage_type(name: &str) -> usize {
    DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a damage type")
}

fn death_type(name: &str) -> usize {
    DEATH_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a death type")
}

fn clear_info(source: usize, amount: f32) -> DamageInfo {
    DamageInfo {
        damage_type: damage_type("KILL_GARRISONED"),
        death_type: death_type("NORMAL"),
        source: Some(source),
        amount,
        kill: false,
        status_type: 0,
    }
}

#[test]
fn clearing_a_garrison_kills_its_riders_in_order_and_spares_the_building() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        ctx.players.players[human]
            .relations
            .insert(computer, Relationship::Enemies);
        ctx.players.players[computer]
            .relations
            .insert(human, Relationship::Enemies);

        let attacker = spawn(list, ctx, b"Clearer", human_team, [100.0, 100.0, 0.0]);
        let bunker = spawn(list, ctx, b"Bunker", computer_team, [150.0, 100.0, 0.0]);
        let riders: Vec<usize> = (0..3)
            .map(|i| {
                spawn(
                    list,
                    ctx,
                    b"Rifleman",
                    computer_team,
                    [150.0 + i as f32, 100.0, 0.0],
                )
            })
            .collect();
        enter_garrison(list, ctx, bunker, &riders);
        for &rider in &riders {
            assert_garrisoned(list, bunker, rider);
        }
        let order = contained_riders(list, bunker);
        assert_eq!(order.len(), 3);

        attempt_damage(list, ctx, bunker, &clear_info(attacker, 2.9)).unwrap();

        // The first two in contained order die, scoring the attacker; the
        // third is untouched.
        assert!(list.objects[order[0]].effectively_dead);
        assert!(list.objects[order[1]].effectively_dead);
        assert!(!list.objects[order[2]].effectively_dead);
        assert_eq!(health(&list.objects[order[2]]), 100.0);
        assert_eq!(list.objects[attacker].experience, 10);
        // REAL_TO_INT_CEIL adds 0x3F7FFFFF and truncates (ea-BaseType.h:222-243), so each whole award n > 0 becomes n + 1 (two kills of 5).
        assert_eq!(ctx.players.players[human].skill_points, 12);
        // The building itself takes no health damage from a clear.
        assert_eq!(health(&list.objects[bunker]), 200.0);
        assert!(!list.objects[bunker].effectively_dead);
        assert_eq!(contained_riders(list, bunker), vec![order[2]]);
    });
}

#[test]
fn an_immune_garrison_loses_no_riders_to_a_clear_but_takes_normal_damage() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        ctx.players.players[human]
            .relations
            .insert(computer, Relationship::Enemies);
        ctx.players.players[computer]
            .relations
            .insert(human, Relationship::Enemies);

        let attacker = spawn(list, ctx, b"Clearer", human_team, [100.0, 100.0, 0.0]);
        let shelter = spawn(list, ctx, b"Shelter", computer_team, [150.0, 100.0, 0.0]);
        let riders: Vec<usize> = (0..2)
            .map(|i| {
                spawn(
                    list,
                    ctx,
                    b"Rifleman",
                    computer_team,
                    [150.0 + i as f32, 100.0, 0.0],
                )
            })
            .collect();
        enter_garrison(list, ctx, shelter, &riders);
        for &rider in &riders {
            assert_garrisoned(list, shelter, rider);
        }
        let mut order = contained_riders(list, shelter);
        order.sort_unstable();
        let mut expected = riders.clone();
        expected.sort_unstable();
        assert_eq!(order, expected);

        // `ImmuneToClearBuildingAttacks`: no rider dies and no health is
        // taken by this damage type.
        attempt_damage(list, ctx, shelter, &clear_info(attacker, 5.0)).unwrap();
        assert!(!list.objects[riders[0]].effectively_dead);
        assert!(!list.objects[riders[1]].effectively_dead);
        assert_eq!(health(&list.objects[shelter]), 200.0);
        assert_eq!(list.objects[attacker].experience, 0);
        assert_eq!(ctx.players.players[human].skill_points, 0);
        assert_eq!(contained_riders(list, shelter).len(), riders.len());

        // The same body still takes ordinary damage normally.
        let normal = DamageInfo {
            damage_type: damage_type("UNRESISTABLE"),
            death_type: death_type("NORMAL"),
            source: Some(attacker),
            amount: 10.0,
            kill: false,
            status_type: 0,
        };
        attempt_damage(list, ctx, shelter, &normal).unwrap();
        assert_eq!(health(&list.objects[shelter]), 190.0);
        assert!(!list.objects[riders[0]].effectively_dead);
        assert!(!list.objects[riders[1]].effectively_dead);
    });
}

#[test]
fn an_empty_garrison_has_no_one_to_clear_and_keeps_its_health() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        ctx.players.players[human]
            .relations
            .insert(computer, Relationship::Enemies);

        let attacker = spawn(list, ctx, b"Clearer", human_team, [100.0, 100.0, 0.0]);
        let bunker = spawn(list, ctx, b"Bunker", computer_team, [150.0, 100.0, 0.0]);

        attempt_damage(list, ctx, bunker, &clear_info(attacker, 3.0)).unwrap();
        assert_eq!(health(&list.objects[bunker]), 200.0);
        assert!(!list.objects[bunker].effectively_dead);
        assert_eq!(list.objects[attacker].experience, 0);
        assert_eq!(ctx.players.players[human].skill_points, 0);
    });
}

#[test]
fn entering_a_garrison_joins_the_building_to_the_riders_player() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();

        let bunker = spawn(list, ctx, b"Bunker", computer_team, [150.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Rifleman", human_team, [150.0, 100.0, 0.0]);
        let original = list.objects[bunker].team;
        assert_eq!(original, computer_team);
        enter_garrison(list, ctx, bunker, &[rider]);
        assert_garrisoned(list, bunker, rider);
        // `GarrisonContain::recalcApparentControllingPlayer`: the building
        // joins its first rider's player.
        assert_eq!(list.objects[bunker].team, human_team);

        // With the last rider gone, the building goes back to its team.
        iron_dunes_logic::destroy::destroy_object(list, ctx, rider).unwrap();
        assert_eq!(list.objects[bunker].team, original);
        assert_eq!(
            list.objects[bunker].status & status_bit("CAN_ATTACK"),
            0,
            "an empty garrison cannot attack"
        );
    });
}

#[test]
fn a_clear_weapon_fired_by_the_ai_clears_the_garrison_not_the_building() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        ctx.players.players[human]
            .relations
            .insert(computer, Relationship::Enemies);
        ctx.players.players[computer]
            .relations
            .insert(human, Relationship::Enemies);

        let attacker = spawn(list, ctx, b"Clearer", human_team, [100.0, 100.0, 0.0]);
        let bunker = spawn(list, ctx, b"Bunker", computer_team, [150.0, 100.0, 0.0]);
        let riders: Vec<usize> = (0..3)
            .map(|i| {
                spawn(
                    list,
                    ctx,
                    b"Rifleman",
                    computer_team,
                    [150.0 + i as f32, 100.0, 0.0],
                )
            })
            .collect();
        enter_garrison(list, ctx, bunker, &riders);
        let order = contained_riders(list, bunker);
        assert_eq!(order.len(), 3);

        let module = ai_module(list, attacker);
        ai_attack_object_with_max_shots(
            list,
            ctx,
            attacker,
            module,
            bunker,
            1,
            CommandSource::Script,
        )
        .unwrap();
        for _ in 0..120 {
            partition::update(list, ctx).unwrap();
            update_objects(list, ctx).unwrap();
            if list.objects[order[0]].effectively_dead && list.objects[order[1]].effectively_dead {
                break;
            }
        }

        assert!(list.objects[order[0]].effectively_dead);
        assert!(list.objects[order[1]].effectively_dead);
        assert!(!list.objects[order[2]].effectively_dead);
        assert_eq!(health(&list.objects[order[2]]), 100.0);
        assert_eq!(health(&list.objects[bunker]), 200.0);
        assert_eq!(list.objects[attacker].experience, 10);
        // REAL_TO_INT_CEIL adds 0x3F7FFFFF and truncates (ea-BaseType.h:222-243), so each whole award n > 0 becomes n + 1 (two kills of 5).
        assert_eq!(ctx.players.players[human].skill_points, 12);
    });
}

#[test]
fn estimate_damage_is_one_only_for_an_occupied_non_immune_garrison() {
    with_game(|list, ctx, _human, computer| {
        let computer_team = ctx.players.players[computer].default_team.unwrap();

        let bunker = spawn(list, ctx, b"Bunker", computer_team, [150.0, 100.0, 0.0]);
        let shelter = spawn(list, ctx, b"Shelter", computer_team, [250.0, 100.0, 0.0]);
        // Empty: `ActiveBody::estimateDamage` says no one is there to kill.
        assert_eq!(
            estimate_damage(list, ctx, bunker, damage_type("KILL_GARRISONED"), 7.0).unwrap(),
            0.0
        );
        assert_eq!(
            estimate_damage(list, ctx, shelter, damage_type("KILL_GARRISONED"), 7.0).unwrap(),
            0.0
        );

        let bunker_riders: Vec<usize> = (0..2)
            .map(|i| {
                spawn(
                    list,
                    ctx,
                    b"Rifleman",
                    computer_team,
                    [150.0 + i as f32, 100.0, 0.0],
                )
            })
            .collect();
        let shelter_riders: Vec<usize> = (0..2)
            .map(|i| {
                spawn(
                    list,
                    ctx,
                    b"Rifleman",
                    computer_team,
                    [250.0 + i as f32, 100.0, 0.0],
                )
            })
            .collect();
        enter_garrison(list, ctx, bunker, &bunker_riders);
        enter_garrison(list, ctx, shelter, &shelter_riders);

        // Occupied and not immune: exactly one, whatever the amount.
        assert_eq!(
            estimate_damage(list, ctx, bunker, damage_type("KILL_GARRISONED"), 7.0).unwrap(),
            1.0
        );
        // Occupied but `ImmuneToClearBuildingAttacks`.
        assert_eq!(
            estimate_damage(list, ctx, shelter, damage_type("KILL_GARRISONED"), 7.0).unwrap(),
            0.0
        );
    });
}
