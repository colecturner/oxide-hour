// Focused tests for `SquishCollide::onCollide`, based on EA's
// SquishCollide.cpp and SpecialAbilityUpdate.cpp; see
// reference/ea-SquishCollide.cpp and reference/ea-SpecialAbilityUpdate.cpp.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{health, BodyGlobals};
use oxide_hour_logic::capture::{is_undetected_defector, UNDETECTED_DEFECTOR};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::special_power::do_special_power_at_object;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::io;

/// `HUGE_DAMAGE_AMOUNT`, to make sure the squished object dies.
const HUGE_DAMAGE_AMOUNT: f32 = 999_999.0;

const OBJECTS: &str = r#"
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower TankHunterTnt
  Enum = SPECIAL_TANKHUNTER_TNT_ATTACK
  ReloadTime = 0
End
SpecialPower SecondTankHunterTnt
  Enum = SPECIAL_TANKHUNTER_TNT_ATTACK
  ReloadTime = 0
End
SpecialPower NameTrapTnt
  Enum = SPECIAL_TIMED_CHARGES
  ReloadTime = 0
End
SpecialPower SPECIAL_TANKHUNTER_TNT_ATTACK
  Enum = SPECIAL_TIMED_CHARGES
  ReloadTime = 0
End
Object Crusher
  KindOf = VEHICLE
  CrusherLevel = 1
  CrushableLevel = 0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
Object LevelZeroCrusher
  KindOf = VEHICLE
  CrusherLevel = 0
  CrushableLevel = 0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
Object Squishable
  KindOf = INFANTRY
  CrushableLevel = 5
  Behavior = SquishCollide ModuleTag_Squish
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000000
    InitialHealth = 1000000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object TankHunter
  KindOf = INFANTRY
  CrushableLevel = 5
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = SquishCollide ModuleTag_Squish
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = TankHunterTnt
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = TankHunterTnt
    StartAbilityRange = 100
    PreparationTime = 100000
    UnpackTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000000
    InitialHealth = 1000000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object TwoTankHunter
  KindOf = INFANTRY
  CrushableLevel = 5
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = SquishCollide ModuleTag_Squish
  End
  Behavior = SpecialAbility ModuleTag_PowerOne
    SpecialPowerTemplate = TankHunterTnt
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbility ModuleTag_PowerTwo
    SpecialPowerTemplate = SecondTankHunterTnt
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_AbilityOne
    SpecialPowerTemplate = TankHunterTnt
    StartAbilityRange = 100
    PreparationTime = 100000
    UnpackTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Behavior = SpecialAbilityUpdate ModuleTag_AbilityTwo
    SpecialPowerTemplate = SecondTankHunterTnt
    StartAbilityRange = 100
    PreparationTime = 100000
    UnpackTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000000
    InitialHealth = 1000000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object NameTrapHunter
  KindOf = INFANTRY
  CrushableLevel = 5
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = SquishCollide ModuleTag_Squish
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = SPECIAL_TANKHUNTER_TNT_ATTACK
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = SPECIAL_TANKHUNTER_TNT_ATTACK
    StartAbilityRange = 100
    PreparationTime = 100000
    UnpackTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000000
    InitialHealth = 1000000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Hijacker
  KindOf = INFANTRY
  CrushableLevel = 5
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = HijackerUpdate ModuleTag_Hijack
  End
  Behavior = SquishCollide ModuleTag_Squish
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000000
    InitialHealth = 1000000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
"#;

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("VictimOwner", false), ("CrusherOwner", false)] {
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
    // A crusher may crush the other player's objects.
    players.players[1]
        .relations
        .insert(2, Relationship::Enemies);
    players.players[2]
        .relations
        .insert(1, Relationship::Enemies);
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
    f(&mut list, &mut ctx);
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

fn set_crusher_velocity(list: &mut ObjectList, crusher: usize, velocity: [f32; 3]) {
    let module = list.objects[crusher]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Physics(_)))
        .expect("a physics module");
    let ModuleState::Physics(physics) = &mut list.objects[crusher].modules[module].state else {
        unreachable!("a physics module")
    };
    physics.vel = velocity;
}

fn make_crusher(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template: &[u8],
    team: usize,
    pos: [f32; 3],
    velocity: [f32; 3],
) -> usize {
    let crusher = spawn(list, ctx, template, team, pos);
    set_crusher_velocity(list, crusher, velocity);
    crusher
}

fn run(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> io::Result<()> {
    let result = update_objects(list, ctx);
    assert!(
        !result
            .as_ref()
            .err()
            .is_some_and(|e| e.kind() == io::ErrorKind::Unsupported),
        "{result:?}"
    );
    result
}

fn last_damage_source(list: &ObjectList, object: usize) -> Option<u32> {
    let body = list.objects[object].body?;
    match &list.objects[object].modules[body].state {
        ModuleState::ActiveBody(body) => Some(body.last_damage_source),
        _ => None,
    }
}

fn has_active_special_ability(list: &ObjectList, object: usize) -> bool {
    list.objects[object]
        .modules
        .iter()
        .any(|m| matches!(&m.state, ModuleState::SpecialAbility(state) if state.active))
}

fn set_ai_goal(list: &mut ObjectList, object: usize, goal: u32) {
    let module = pathfind::ai_module(list, object).expect("an AI");
    let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state else {
        panic!("an AI module");
    };
    ai.machine.as_mut().expect("an AI machine").goal_object = goal;
}

/// `SquishCollide::onCollide` crushes a defector with the shared
/// `HUGE_DAMAGE_AMOUNT` and then calls `friend_setUndetectedDefector(FALSE)`.
#[test]
fn a_squished_undetected_defector_takes_the_huge_crush_and_is_given_away() {
    with_game(|list, ctx| {
        let victim_team = ctx.players.players[1].default_team.unwrap();
        let crusher_team = ctx.players.players[2].default_team.unwrap();
        let victim = spawn(list, ctx, b"Squishable", victim_team, [104.0, 100.0, 0.0]);
        list.objects[victim].status |= UNDETECTED_DEFECTOR;
        let crusher = make_crusher(
            list,
            ctx,
            b"Crusher",
            crusher_team,
            [100.0, 100.0, 0.0],
            [1.0, 0.0, 0.0],
        );
        // `Object::getRelationship` treats an undetected defector as an ally
        // to everyone else. A crusher that is itself an undetected defector
        // sees it as neutral instead, so the crush path is reached and the
        // victim's own secret is given away.
        list.objects[crusher].status |= UNDETECTED_DEFECTOR;
        let crusher_id = list.objects[crusher].id;

        run(list, ctx).unwrap();

        assert_eq!(
            health(&list.objects[victim]),
            1_000_000.0 - HUGE_DAMAGE_AMOUNT
        );
        assert!(!list.objects[victim].effectively_dead);
        assert_eq!(last_damage_source(list, victim), Some(crusher_id));
        assert!(!is_undetected_defector(list, victim));
    });
}

/// The tank hunter's active TNT attack is looked up by the special power's
/// resolved `SpecialPowerType`, not by the template's name.
#[test]
fn an_active_tank_hunter_tnt_attack_spares_its_crusher_target() {
    with_game(|list, ctx| {
        let victim_team = ctx.players.players[1].default_team.unwrap();
        let crusher_team = ctx.players.players[2].default_team.unwrap();
        let victim = spawn(list, ctx, b"TankHunter", victim_team, [104.0, 100.0, 0.0]);
        let crusher = make_crusher(
            list,
            ctx,
            b"Crusher",
            crusher_team,
            [100.0, 100.0, 0.0],
            [1.0, 0.0, 0.0],
        );
        do_special_power_at_object(list, ctx, victim, b"TankHunterTnt", crusher).unwrap();
        assert!(has_active_special_ability(list, victim));
        set_ai_goal(list, victim, list.objects[crusher].id);

        run(list, ctx).unwrap();

        assert_eq!(health(&list.objects[victim]), 1_000_000.0);
        assert!(!list.objects[victim].effectively_dead);
    });
}

/// `findSpecialAbilityUpdate` takes the first module of the type: a later
/// active TNT ability does not stand in for an earlier inactive one.
#[test]
fn only_the_first_matching_tnt_ability_is_consulted() {
    with_game(|list, ctx| {
        let victim_team = ctx.players.players[1].default_team.unwrap();
        let crusher_team = ctx.players.players[2].default_team.unwrap();
        let victim = spawn(
            list,
            ctx,
            b"TwoTankHunter",
            victim_team,
            [104.0, 100.0, 0.0],
        );
        let crusher = make_crusher(
            list,
            ctx,
            b"Crusher",
            crusher_team,
            [100.0, 100.0, 0.0],
            [1.0, 0.0, 0.0],
        );
        do_special_power_at_object(list, ctx, victim, b"SecondTankHunterTnt", crusher).unwrap();
        assert!(has_active_special_ability(list, victim));
        set_ai_goal(list, victim, list.objects[crusher].id);

        run(list, ctx).unwrap();

        assert_eq!(
            health(&list.objects[victim]),
            1_000_000.0 - HUGE_DAMAGE_AMOUNT
        );
    });
}

/// A template named like the enum but resolving to another power type is not
/// a tank-hunter TNT attack.
#[test]
fn a_power_named_like_the_type_but_resolving_elsewhere_does_not_spare() {
    with_game(|list, ctx| {
        let victim_team = ctx.players.players[1].default_team.unwrap();
        let crusher_team = ctx.players.players[2].default_team.unwrap();
        let victim = spawn(
            list,
            ctx,
            b"NameTrapHunter",
            victim_team,
            [104.0, 100.0, 0.0],
        );
        let crusher = make_crusher(
            list,
            ctx,
            b"Crusher",
            crusher_team,
            [100.0, 100.0, 0.0],
            [1.0, 0.0, 0.0],
        );
        do_special_power_at_object(list, ctx, victim, b"SPECIAL_TANKHUNTER_TNT_ATTACK", crusher)
            .unwrap();
        assert!(has_active_special_ability(list, victim));
        set_ai_goal(list, victim, list.objects[crusher].id);

        run(list, ctx).unwrap();

        assert_eq!(
            health(&list.objects[victim]),
            1_000_000.0 - HUGE_DAMAGE_AMOUNT
        );
    });
}

#[test]
fn a_crusher_level_zero_does_not_squish() {
    with_game(|list, ctx| {
        let victim_team = ctx.players.players[1].default_team.unwrap();
        let crusher_team = ctx.players.players[2].default_team.unwrap();
        let victim = spawn(list, ctx, b"Squishable", victim_team, [104.0, 100.0, 0.0]);
        make_crusher(
            list,
            ctx,
            b"LevelZeroCrusher",
            crusher_team,
            [100.0, 100.0, 0.0],
            [1.0, 0.0, 0.0],
        );

        run(list, ctx).unwrap();

        assert_eq!(health(&list.objects[victim]), 1_000_000.0);
        assert!(!list.objects[victim].effectively_dead);
    });
}

#[test]
fn an_ally_is_not_squished() {
    with_game(|list, ctx| {
        let team = ctx.players.players[2].default_team.unwrap();
        let victim = spawn(list, ctx, b"Squishable", team, [104.0, 100.0, 0.0]);
        make_crusher(
            list,
            ctx,
            b"Crusher",
            team,
            [100.0, 100.0, 0.0],
            [1.0, 0.0, 0.0],
        );

        run(list, ctx).unwrap();

        assert_eq!(health(&list.objects[victim]), 1_000_000.0);
        assert!(!list.objects[victim].effectively_dead);
    });
}

#[test]
fn a_non_overlapping_crusher_does_not_squish() {
    with_game(|list, ctx| {
        let victim_team = ctx.players.players[1].default_team.unwrap();
        let crusher_team = ctx.players.players[2].default_team.unwrap();
        let victim = spawn(list, ctx, b"Squishable", victim_team, [140.0, 100.0, 0.0]);
        make_crusher(
            list,
            ctx,
            b"Crusher",
            crusher_team,
            [100.0, 100.0, 0.0],
            [1.0, 0.0, 0.0],
        );

        run(list, ctx).unwrap();

        assert_eq!(health(&list.objects[victim]), 1_000_000.0);
        assert!(!list.objects[victim].effectively_dead);
    });
}

#[test]
fn a_crusher_not_moving_toward_the_victim_does_not_squish() {
    with_game(|list, ctx| {
        let victim_team = ctx.players.players[1].default_team.unwrap();
        let crusher_team = ctx.players.players[2].default_team.unwrap();
        let victim = spawn(list, ctx, b"Squishable", victim_team, [104.0, 100.0, 0.0]);
        make_crusher(
            list,
            ctx,
            b"Crusher",
            crusher_team,
            [100.0, 100.0, 0.0],
            [-1.0, 0.0, 0.0],
        );

        run(list, ctx).unwrap();

        assert_eq!(health(&list.objects[victim]), 1_000_000.0);
        assert!(!list.objects[victim].effectively_dead);
    });
}

/// `HijackerUpdate` spares an object targeting the crusher even without an
/// active TNT ability.
#[test]
fn a_hijacker_targeting_the_crusher_is_spared() {
    with_game(|list, ctx| {
        let victim_team = ctx.players.players[1].default_team.unwrap();
        let crusher_team = ctx.players.players[2].default_team.unwrap();
        let victim = spawn(list, ctx, b"Hijacker", victim_team, [104.0, 100.0, 0.0]);
        let crusher = make_crusher(
            list,
            ctx,
            b"Crusher",
            crusher_team,
            [100.0, 100.0, 0.0],
            [1.0, 0.0, 0.0],
        );
        set_ai_goal(list, victim, list.objects[crusher].id);

        run(list, ctx).unwrap();

        assert_eq!(health(&list.objects[victim]), 1_000_000.0);
        assert!(!list.objects[victim].effectively_dead);
    });
}
