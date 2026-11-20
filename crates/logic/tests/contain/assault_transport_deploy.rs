// `Weapon::privateFireWeapon`'s `DAMAGE_DEPLOY` branch and the
// `AssaultTransportAIUpdate` state it drives: `beginAssault` remembers the
// victim as the designated target, healthy contained members leave to
// attack it, wounded outside members go back inside to be healed, an
// attack-object order from outside the AI resets the transport and is
// remembered, and a dead transport gives its members final orders.
//
// References: reference/ea-Weapon.cpp:2519-2531 (the DAMAGE_DEPLOY arm),
// reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/
// Object/Update/AIUpdate/AssaultTransportAIUpdate.cpp:88-135 (the command
// reset and beginAssault), :150-320 (member cleanup, joining, and
// designated-target orders), :386-486 (isAttackPointless, isMemberWounded,
// isMemberHealthy, retrieveMembers and giveFinalOrders), and
// reference/ea-AssaultTransportAIUpdate.h:83-110.
//
// The transport is the retail-shaped ChinaVehicleTroopCrawler with its
// eight Redguards; a dummy target stands in for the enemy. The deploying
// weapon is a zero-damage DEPLOY weapon, as the retail troop crawler's.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
use iron_dunes_logic::ai::moving::ai_move_to_position;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, AiStateId, AssaultTransport, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::weapon::fire_weapon_at_object;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// `NO_MAX_SHOTS_LIMIT`, which attack commands use.
/// `m_designatedTarget`, if it names an object.
fn designated(
    state: &iron_dunes_logic::module::AssaultTransport,
) -> Option<iron_dunes_logic::object::ObjectId> {
    (state.designated_target != iron_dunes_logic::object::INVALID_ID)
        .then_some(state.designated_target)
}

const NO_MAX_SHOTS_LIMIT: i32 = 0x7fff_ffff;

const OBJECTS: &str = "\
PlayerTemplate FactionChina
  Side = China
  PlayableSide = Yes
End
Locomotor TroopCrawlerLocomotor
  Surfaces = GROUND
  Speed = 40
  TurnRate = 120
  Acceleration = 1000
  Braking = 1000
  Appearance = FOUR_WHEELS
End
Locomotor RedguardLocomotor
  Surfaces = GROUND
  Speed = 25
  TurnRate = 500
  Acceleration = 100
  Braking = 150
  Appearance = TWO_LEGS
End
Weapon TroopDeploy
  AttackRange = 100.0
  PrimaryDamage = 0.0
  DamageType = DEPLOY
  ClipSize = 1
  ClipReloadTime = 1000
End
Weapon RedguardRifle
  AttackRange = 100.0
  PrimaryDamage = 5.0
  ClipSize = 100
  ClipReloadTime = 1000
End
Object ChinaInfantryRedguard
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 120.0
    InitialHealth = 120.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL RedguardLocomotor
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
  End
  WeaponSet
    Weapon = PRIMARY RedguardRifle
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 7.0
  GeometryMinorRadius = 7.0
  GeometryHeight = 12.0
  GeometryIsSmall = Yes
End
Object TargetDummy
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL RedguardLocomotor
  Geometry = CYLINDER
  GeometryMajorRadius = 7.0
  GeometryMinorRadius = 7.0
  GeometryHeight = 12.0
  GeometryIsSmall = Yes
End
Object ChinaVehicleTroopCrawler
  KindOf = VEHICLE TRANSPORT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 240.0
    InitialHealth = 240.0
  End
  Behavior = AssaultTransportAIUpdate ModuleTag_NewAI
    MembersGetHealedAtLifeRatio = 0.5
  End
  Locomotor = SET_NORMAL TroopCrawlerLocomotor
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 50.0
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 8
    InitialPayload = ChinaInfantryRedguard 8
    ScatterNearbyOnExit = No
    HealthRegen%PerSec = 10
    DamagePercentToUnits = 10%
    AllowInsideKindOf = INFANTRY
    ExitDelay = 250
    NumberOfExitPaths = 3
    GoAggressiveOnExit = Yes
  End
  WeaponSet
    Weapon = PRIMARY TroopDeploy
  End
  Geometry = BOX
  GeometryMajorRadius = 22.0
  GeometryMinorRadius = 9.0
  GeometryHeight = 13.0
  GeometryIsSmall = No
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, (usize, usize)),
{
    let mut data = GameData::default();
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
    let team = players.players[1].default_team.expect("the human's team");
    let enemy = players.players[2]
        .default_team
        .expect("the computer's team");
    players.players[1]
        .relations
        .insert(2, Relationship::Enemies);
    players.players[2]
        .relations
        .insert(1, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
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
        // Keep idle moods from finding targets of their own.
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
    // The test objects clear no shroud, and a human's unit may not enter
    // what is fogged for it (`isObjectShroudedForAction`): every player
    // sees the whole map, as the human would see its own transport.
    for player in 0..ctx.players.players.len() {
        list.partition.reveal_map_for_player_permanently(player);
    }
    f(&mut list, &mut ctx, (team, enemy));
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    let module = ai_module(list, object);
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state
}

fn assault_state(list: &ObjectList, object: usize) -> &AssaultTransport {
    ai_state(list, object)
        .assault_transport
        .as_ref()
        .expect("an assault transport")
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

/// The initial payload joins as new members (see the first test); a
/// player's move resets the transport so they rejoin as ordinary members.
fn rejoin_as_ordinary_members(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    crawler: usize,
) {
    let module = ai_module(list, crawler);
    ai_move_to_position(
        list,
        ctx,
        crawler,
        module,
        [100.0, 100.0, 0.0],
        CommandSource::Player,
    )
    .expect("the player's move resets the transport");
    update_objects(list, ctx).expect("the members rejoin as ordinary members");
}

fn set_health(list: &mut ObjectList, object: usize, health: f32) {
    let body = list.objects[object].body.expect("a body");
    let ModuleState::ActiveBody(body) = &mut list.objects[object].modules[body].state else {
        unreachable!("an ActiveBody")
    };
    body.current_health = health;
}

/// A deploying shot at an object begins the assault: the victim becomes
/// the designated target, and the transport's next updates send its
/// healthy contained members out to attack it.
#[test]
fn a_deploying_shot_sets_the_designated_target_and_ejects_the_members() {
    with_game(|list, ctx, (team, enemy)| {
        let crawler = spawn(
            list,
            ctx,
            b"ChinaVehicleTroopCrawler",
            team,
            [100.0, 100.0, 0.0],
        );
        let target = spawn(list, ctx, b"TargetDummy", enemy, [140.0, 100.0, 0.0]);
        for _ in 0..4 {
            update_objects(list, ctx).expect("the troop crawler's updates");
        }
        assert_eq!(assault_state(list, crawler).members.len(), 8);
        assert_eq!(designated(assault_state(list, crawler)), None);
        // The payload is created by the contain's first update, after the
        // AI's, which has already set `m_newOccupantsAreNewMembers`; so the
        // initial payload joins as new members. A player's order resets the
        // transport, and the occupants rejoin as ordinary members.
        assert!(assault_state(list, crawler)
            .members
            .iter()
            .all(|member| member.new_member));
        let module = ai_module(list, crawler);
        ai_move_to_position(
            list,
            ctx,
            crawler,
            module,
            [100.0, 100.0, 0.0],
            CommandSource::Player,
        )
        .expect("the player's move resets the transport");
        update_objects(list, ctx).expect("the members rejoin as ordinary members");
        assert_eq!(assault_state(list, crawler).members.len(), 8);
        assert!(assault_state(list, crawler)
            .members
            .iter()
            .all(|member| !member.new_member));

        fire_weapon_at_object(list, ctx, crawler, 0, target)
            .expect("the deploying shot fires, as the original's");
        assert_eq!(
            designated(assault_state(list, crawler)),
            Some(list.objects[target].id),
            "beginAssault remembers the shot's victim"
        );
        // The healthy contained members are told to leave; the exit delay
        // then lets them get out and attack the designated target.
        let mut attacked = false;
        for _ in 0..400 {
            update_objects(list, ctx).expect("the assault's member orders are ported");
            if assault_state(list, crawler)
                .members
                .iter()
                .filter_map(|member| list.find(member.id))
                .any(|member| {
                    matches!(
                        ai_state(list, member).machine.as_ref().map(|m| &m.state),
                        Some(AiStateId::Attack(state)) if state.goal == list.objects[target].id
                    )
                })
            {
                attacked = true;
                break;
            }
        }
        assert!(attacked, "an outside healthy member attacks the target");
    });
}

/// A wounded member outside goes back inside to be healed
/// (`isMemberWounded` and `aiEnter`); a healthy one keeps attacking.
#[test]
fn a_wounded_member_returns_to_the_transport() {
    with_game(|list, ctx, (team, enemy)| {
        let crawler = spawn(
            list,
            ctx,
            b"ChinaVehicleTroopCrawler",
            team,
            [100.0, 100.0, 0.0],
        );
        let target = spawn(list, ctx, b"TargetDummy", enemy, [140.0, 100.0, 0.0]);
        for _ in 0..4 {
            update_objects(list, ctx).expect("the troop crawler's updates");
        }
        rejoin_as_ordinary_members(list, ctx, crawler);
        fire_weapon_at_object(list, ctx, crawler, 0, target).expect("the deploying shot fires");
        for _ in 0..400 {
            update_objects(list, ctx).expect("the members leave and attack");
            if assault_state(list, crawler)
                .members
                .iter()
                .filter_map(|member| list.find(member.id))
                .any(|member| list.objects[member].contained_by.is_none())
            {
                break;
            }
        }
        let outside = assault_state(list, crawler)
            .members
            .iter()
            .filter_map(|member| list.find(member.id))
            .find(|&member| list.objects[member].contained_by.is_none())
            .expect("a member left the transport");
        // Below the module's 0.5 healing ratio.
        set_health(list, outside, 30.0);

        let mut returned = false;
        for _ in 0..400 {
            update_objects(list, ctx).expect("the wounded member's heal order is ported");
            if list.objects[outside].contained_by == Some(crawler) {
                returned = true;
                break;
            }
        }
        assert!(returned, "the wounded member goes back inside");
    });
}

/// An attack-object order from outside the AI resets the transport first,
/// then its base AI attack fires the deploying weapon and begins the
/// assault (the designated target comes from that shot).
#[test]
fn a_player_attack_object_resets_then_begins_the_assault() {
    with_game(|list, ctx, (team, enemy)| {
        let crawler = spawn(
            list,
            ctx,
            b"ChinaVehicleTroopCrawler",
            team,
            [100.0, 100.0, 0.0],
        );
        let target = spawn(list, ctx, b"TargetDummy", enemy, [140.0, 100.0, 0.0]);
        for _ in 0..4 {
            update_objects(list, ctx).expect("the troop crawler's updates");
        }
        let module = ai_module(list, crawler);
        assert_eq!(assault_state(list, crawler).members.len(), 8);
        ai_attack_object_with_max_shots(
            list,
            ctx,
            crawler,
            module,
            target,
            NO_MAX_SHOTS_LIMIT,
            CommandSource::Player,
        )
        .expect("an attack-object order is ported");
        assert!(
            assault_state(list, crawler).members.is_empty(),
            "the order resets the transport's own state"
        );

        let mut begun = false;
        for _ in 0..100 {
            update_objects(list, ctx).expect("the attack fires the deploy weapon");
            if designated(assault_state(list, crawler)) == Some(list.objects[target].id) {
                begun = true;
                break;
            }
        }
        assert!(begun, "the deploy weapon's shot begins the assault");
    });
}

/// `giveFinalOrders`: a dead transport hands its attack-object order to
/// its members from the player and stops them chasing.
#[test]
fn a_dead_transport_gives_its_members_final_orders() {
    with_game(|list, ctx, (team, enemy)| {
        let crawler = spawn(
            list,
            ctx,
            b"ChinaVehicleTroopCrawler",
            team,
            [100.0, 100.0, 0.0],
        );
        let target = spawn(list, ctx, b"TargetDummy", enemy, [140.0, 100.0, 0.0]);
        for _ in 0..4 {
            update_objects(list, ctx).expect("the troop crawler's updates");
        }
        let module = ai_module(list, crawler);
        ai_attack_object_with_max_shots(
            list,
            ctx,
            crawler,
            module,
            target,
            NO_MAX_SHOTS_LIMIT,
            CommandSource::Player,
        )
        .expect("the attack-object order is ported");
        // Let the deploying shot begin the assault and the members leave.
        for _ in 0..400 {
            update_objects(list, ctx).expect("the assault begins and the members leave");
            if assault_state(list, crawler)
                .members
                .iter()
                .filter_map(|member| list.find(member.id))
                .any(|member| list.objects[member].contained_by.is_none())
            {
                break;
            }
        }
        list.objects[crawler].effectively_dead = true;
        update_objects(list, ctx).expect("the dead transport's final orders are ported");

        let members = assault_state(list, crawler).members.clone();
        assert!(!members.is_empty());
        let mut outside = 0;
        for member in members {
            let Some(id) = list.find(member.id) else {
                continue;
            };
            // A member still inside cannot attack from a transport whose
            // passengers may not fire, so only those already out keep at it.
            if list.objects[id].contained_by.is_none() {
                outside += 1;
                assert!(
                    matches!(
                        ai_state(list, id).machine.as_ref().map(|m| &m.state),
                        Some(AiStateId::Attack(state)) if state.goal == list.objects[target].id
                    ),
                    "the member keeps attacking the designated target"
                );
            }
            assert!(
                !ai_state(list, id).allowed_to_chase,
                "the original stops the member chasing"
            );
            assert_eq!(
                ai_state(list, id).last_command_source,
                CommandSource::Player
            );
        }
        assert!(outside > 0, "a member had left before the transport died");
    });
}
