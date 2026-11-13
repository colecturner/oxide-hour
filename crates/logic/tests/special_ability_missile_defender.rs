// `SPECIAL_MISSILE_DEFENDER_LASER_GUIDED_MISSILES`: a Missile Defender shape
// through the real `SpecialAbilityUpdate` lifecycle. The preparation makes the
// laser special object, the trigger locks the secondary weapon and asks the AI
// to attack the target without a shot limit, and `endPreparation` removes the
// laser and applies the original's cleanup quirk of locking the PRIMARY weapon
// again.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::special_ability::SpecialAbility;
use iron_dunes_logic::special_power::do_special_power_at_object;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::weapon::WeaponLock;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// The synthetic Missile Defender shape: `PreparationTime = 0`,
/// `PackTime = 0`, `StartAbilityRange` 300, a PRIMARY rifle and the SECONDARY
/// `LaserGuidedMissile` (AttackRange 300, PrimaryDamage 10). One variant names
/// `BinaryDataStream` as its special object to prove `startPreparation`
/// creates it and `endPreparation` removes it.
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
Weapon MissileDefenderRifle
  PrimaryDamage = 5
  AttackRange = 100
  DamageType = SMALL_ARMS
  DeathType = NORMAL
End
Weapon LaserGuidedMissile
  PrimaryDamage = 10
  AttackRange = 300
  DamageType = SMALL_ARMS
  DeathType = NORMAL
End
SpecialPower LaserGuidedMissiles
  Enum = SPECIAL_MISSILE_DEFENDER_LASER_GUIDED_MISSILES
  ReloadTime = 0
End
SpecialPower LaserGuidedMissilesRecharge
  Enum = SPECIAL_MISSILE_DEFENDER_LASER_GUIDED_MISSILES
  ReloadTime = 10000
End
Object BinaryDataStream
  KindOf = IMMOBILE
End
Object EnemyTank
  KindOf = VEHICLE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object EnemyStructure
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 15
  GeometryHeight = 20
End
Object MissileDefender
  KindOf = INFANTRY
  WeaponSet
    Weapon = PRIMARY MissileDefenderRifle
    Weapon = SECONDARY LaserGuidedMissile
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = LaserGuidedMissiles
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = LaserGuidedMissiles
    StartAbilityRange = 300
    PreparationTime = 0
    PackTime = 0
    UnpackTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object MissileDefenderWithStream
  KindOf = INFANTRY
  WeaponSet
    Weapon = PRIMARY MissileDefenderRifle
    Weapon = SECONDARY LaserGuidedMissile
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = LaserGuidedMissiles
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = LaserGuidedMissiles
    StartAbilityRange = 300
    PreparationTime = 100
    PackTime = 0
    UnpackTime = 0
    SpecialObject = BinaryDataStream
    MaxSpecialObjects = 1
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object MissileDefenderPersistent
  KindOf = INFANTRY IMMOBILE
  WeaponSet
    Weapon = PRIMARY MissileDefenderRifle
    Weapon = SECONDARY LaserGuidedMissile
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = LaserGuidedMissilesRecharge
    StartAbilityRange = 300
    PreparationTime = 0
    PersistentPrepTime = 100
    PersistenceRequiresRecharge = Yes
    PackTime = 0
    UnpackTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = LaserGuidedMissilesRecharge
    UpdateModuleStartsAttack = Yes
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

/// A three-player game with no build lists or map objects.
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
    let mut list = ObjectList::default();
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
        terrain: None,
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
    player: usize,
    pos: [f32; 3],
) -> usize {
    let team = ctx.players.players[player].default_team.unwrap();
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn module_of(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::SpecialAbility(_)))
        .expect("a SpecialAbilityUpdate")
}

fn ability(list: &ObjectList, object: usize) -> &SpecialAbility {
    let ModuleState::SpecialAbility(state) =
        &list.objects[object].modules[module_of(list, object)].state
    else {
        unreachable!("a SpecialAbilityUpdate")
    };
    state
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ai_current_victim(list: &ObjectList, object: usize) -> iron_dunes_logic::object::ObjectId {
    let module = ai_module(list, object);
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state.current_victim
}

/// Run updates until `done`, at most `limit`; whether it became so.
fn run_until(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    limit: u32,
    mut done: impl FnMut(&ObjectList) -> bool,
) -> bool {
    for _ in 0..limit {
        if done(list) {
            return true;
        }
        update_objects(list, ctx).unwrap();
    }
    done(list)
}

fn body_health(list: &ObjectList, object: usize) -> f32 {
    let ModuleState::ActiveBody(body) =
        &list.objects[object].modules[list.objects[object].body.unwrap()].state
    else {
        unreachable!("an active body")
    };
    body.current_health
}

#[test]
fn missile_defender_locks_the_secondary_then_restores_the_primary() {
    with_game(|list, ctx, human, computer| {
        ctx.players.players[human]
            .relations
            .insert(computer, Relationship::Enemies);
        ctx.players.players[computer]
            .relations
            .insert(human, Relationship::Enemies);
        let defender = spawn(list, ctx, b"MissileDefender", human, [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"EnemyTank", computer, [200.0, 100.0, 0.0]);
        let target_id = list.objects[target].id;

        do_special_power_at_object(list, ctx, defender, b"LaserGuidedMissiles", target)
            .expect("the missile defender ability is admitted");
        assert!(ability(list, defender).active);
        assert_eq!(ability(list, defender).target, target_id);

        assert!(run_until(list, ctx, 20, |list| !ability(list, defender).active));

        // `triggerAbilityEffect` locked SECONDARY and called
        // `aiAttackObject`; `endPreparation`'s `killSpecialObjects` then
        // applied its PRIMARY lock, and `finishAbility`'s `aiIdle` cleared
        // the attack's victim, as `AIAttackState::onExit` does in the
        // original. The cleanup lock is the observable quirk here.
        assert_eq!(
            list.objects[defender].weapon_set.current, 0,
            "killSpecialObjects locks the PRIMARY slot"
        );
        assert_eq!(
            list.objects[defender].weapon_set.lock,
            WeaponLock::Temporarily
        );
        assert_eq!(
            ai_current_victim(list, defender),
            iron_dunes_logic::object::INVALID_ID
        );
        assert_eq!(body_health(list, target), 100.0);
    });
}

/// The attack order's target is observable while a persistent ability keeps
/// the AI in its attack state; the non-persistent shape above ends the same
/// frame and its `finishAbility` idles, clearing the victim in the original
/// too.
#[test]
fn missile_defender_orders_the_ai_to_attack_the_target() {
    with_game(|list, ctx, human, computer| {
        ctx.players.players[human]
            .relations
            .insert(computer, Relationship::Enemies);
        ctx.players.players[computer]
            .relations
            .insert(human, Relationship::Enemies);
        let defender = spawn(
            list,
            ctx,
            b"MissileDefenderPersistent",
            human,
            [100.0, 100.0, 0.0],
        );
        // The immobile variant keeps the attack state observable across an
        // AI update; the stock shape's target is at 100 and the ability ends
        // in the same frame (see the test above).
        let target = spawn(list, ctx, b"EnemyTank", computer, [200.0, 100.0, 0.0]);
        let target_id = list.objects[target].id;

        do_special_power_at_object(list, ctx, defender, b"LaserGuidedMissilesRecharge", target)
            .expect("the missile defender ability is admitted");
        assert_eq!(
            ai_current_victim(list, defender),
            iron_dunes_logic::object::INVALID_ID
        );

        assert!(run_until(list, ctx, 20, |list| {
            ai_current_victim(list, defender) == target_id
        }));
        assert!(
            ability(list, defender).active,
            "the persistent ability is still preparing"
        );
        // The secondary lock makes the laser-guided missile the current
        // weapon; the attack state held the target.
        assert_eq!(list.objects[defender].weapon_set.current, 1);
        assert_eq!(
            list.objects[defender].weapon_set.lock,
            WeaponLock::Temporarily
        );
    });
}

#[test]
fn missile_defender_makes_and_removes_the_laser_special_object() {
    with_game(|list, ctx, human, computer| {
        let defender = spawn(
            list,
            ctx,
            b"MissileDefenderWithStream",
            human,
            [100.0, 100.0, 0.0],
        );
        let target = spawn(list, ctx, b"EnemyTank", computer, [200.0, 100.0, 0.0]);
        do_special_power_at_object(list, ctx, defender, b"LaserGuidedMissiles", target).unwrap();

        assert!(run_until(list, ctx, 20, |list| {
            !ability(list, defender).special_object_ids.is_empty()
        }));
        let ids = ability(list, defender).special_object_ids.clone();
        assert_eq!(ids.len(), 1);
        let stream = list.find(ids[0]).expect("the data stream");
        assert_eq!(
            list.objects[stream].template,
            template(ctx, b"BinaryDataStream")
        );

        assert!(run_until(list, ctx, 50, |list| !ability(list, defender).active));
        assert!(ability(list, defender).special_object_ids.is_empty());
        if let Some(stream) = list.find(ids[0]) {
            assert!(list.objects[stream].effectively_dead);
        }
        // `destroyObject` queues the removal; the next logic frame processes
        // the destroy list and drops the id from the lookup.
        update_objects(list, ctx).unwrap();
        assert!(
            list.find(ids[0]).is_none(),
            "the laser was removed by endPreparation"
        );
    });
}

/// Ordered again while preparing, the next preparation's
/// `createSpecialObject` finds the laser limit reached and calls
/// `killSpecialObjects`, which locks the PRIMARY weapon then and there:
/// a Missile Defender re-ordered after its secondary was locked leaves that
/// lock before any `endPreparation` (`ea-SpecialAbilityUpdate.cpp:1685-1720`).
#[test]
fn replacing_the_laser_for_a_new_preparation_locks_the_primary() {
    with_game(|list, ctx, human, computer| {
        let defender = spawn(
            list,
            ctx,
            b"MissileDefenderWithStream",
            human,
            [100.0, 100.0, 0.0],
        );
        let target = spawn(list, ctx, b"EnemyTank", computer, [200.0, 100.0, 0.0]);
        do_special_power_at_object(list, ctx, defender, b"LaserGuidedMissiles", target).unwrap();
        assert!(run_until(list, ctx, 20, |list| {
            !ability(list, defender).special_object_ids.is_empty()
        }));
        let first = ability(list, defender).special_object_ids.clone();

        // As a persistent trigger leaves it: the secondary locked.
        list.objects[defender].weapon_set.current = 1;
        list.objects[defender].weapon_set.lock = WeaponLock::Temporarily;

        do_special_power_at_object(list, ctx, defender, b"LaserGuidedMissiles", target).unwrap();
        assert!(run_until(list, ctx, 20, |list| {
            let ids = &ability(list, defender).special_object_ids;
            !ids.is_empty() && *ids != first
        }));
        assert!(ability(list, defender).active, "still preparing");
        assert_eq!(list.objects[defender].weapon_set.current, 0);
        assert_eq!(
            list.objects[defender].weapon_set.lock,
            WeaponLock::Temporarily
        );
    });
}

#[test]
fn structure_and_hidden_targets_abort_before_the_trigger() {
    with_game(|list, ctx, human, computer| {
        for (name, hidden) in [
            (b"EnemyStructure".as_slice(), false),
            (b"EnemyTank".as_slice(), true),
        ] {
            let defender = spawn(
                list,
                ctx,
                b"MissileDefenderWithStream",
                human,
                [100.0, 100.0, 0.0],
            );
            let target = spawn(list, ctx, name, computer, [200.0, 100.0, 0.0]);
            let health = body_health(list, target);
            if hidden {
                list.objects[target].status |= status_bit("STEALTHED");
                list.objects[target].status &= !status_bit("DETECTED");
            }
            do_special_power_at_object(list, ctx, defender, b"LaserGuidedMissiles", target)
                .unwrap();

            assert!(run_until(list, ctx, 20, |list| !ability(list, defender).active));

            // The abort's `onExit` runs `endPreparation`, whose
            // `killSpecialObjects` applies the original PRIMARY cleanup
            // lock for this power; no trigger ran, so no attack order and
            // no special object.
            assert_eq!(
                list.objects[defender].weapon_set.lock,
                WeaponLock::Temporarily,
                "{name:?}"
            );
            assert_eq!(list.objects[defender].weapon_set.current, 0, "{name:?}");
            assert_eq!(
                ai_current_victim(list, defender),
                iron_dunes_logic::object::INVALID_ID,
                "{name:?}"
            );
            assert!(ability(list, defender).special_object_ids.is_empty());
            assert_eq!(ability(list, defender).prep_frames, 0, "{name:?}");
            assert_eq!(ability(list, defender).anim_frames, 0, "{name:?}");
            assert_eq!(
                list.objects
                    .iter()
                    .filter(|object| object.template == template(ctx, b"BinaryDataStream"))
                    .count(),
                0,
                "no preparation special object was made: {name:?}"
            );
            assert_eq!(body_health(list, target), health, "{name:?}");
        }
    });
}
