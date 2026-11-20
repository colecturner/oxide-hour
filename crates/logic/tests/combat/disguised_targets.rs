//! Disguised, stealthed targets in the AI's mood scan: a bomb truck is
//! attackable only while its disguise's controlling player is the
//! attacker's enemy, and an invalid disguise player index leaves it
//! attackable as the original's null `getNthPlayer` did. A transport is
//! never hidden by the stealthed riders it holds. A stealthed unit itself
//! only scans while idle if its data says so or its stealth is a special
//! power's.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectId, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::stealth;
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
  DeathType = NORMAL
End
Locomotor Legs
  Surfaces = GROUND
  Appearance = TWO_LEGS
End
Locomotor WalkLegs
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object Hunter
  KindOf = INFANTRY
  VisionRange = 200.0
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
  GeometryMajorRadius = 4.0
End
Object ScrambledHunter
  KindOf = INFANTRY
  VisionRange = 200.0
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
  Behavior = StealthUpdate ModuleTag_Stealth
    StealthDelay = 0
    InnateStealth = No
    GrantedBySpecialPower = Yes
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
End
Object HiddenHunter
  KindOf = INFANTRY
  VisionRange = 200.0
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
  Behavior = StealthUpdate ModuleTag_Stealth
    StealthDelay = 0
    InnateStealth = No
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
End
Object Sneak
  KindOf = INFANTRY STEALTH_GARRISON
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
End
Object Carrier
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = INFANTRY
    InitialPayload = Sneak 1
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8.0
End
Object BombTruck
  KindOf = VEHICLE DISGUISER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
    DisguisesAsTeam = Yes
    DisguiseTransitionTime = 100
    DisguiseRevealTransitionTime = 1000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8.0
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20.0
  GeometryHeight = 20.0
End
Object Walker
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
  Locomotor = SET_NORMAL WalkLegs
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
  GeometryHeight = 8.0
End
Object SneakWalker
  KindOf = INFANTRY STEALTH_GARRISON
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
  Locomotor = SET_NORMAL WalkLegs
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
  GeometryHeight = 8.0
End
Object LookModel
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8.0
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
    // A mood's range is vision times this modifier; the game data's is 0.
    data.ai_data.guard_outer_modifier_ai = 2.0;
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [
        ("", false),
        ("Computer", false),
        ("Human", true),
        ("Ally", false),
    ] {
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

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let player1 = players
        .players
        .iter()
        .position(|p| p.name == b"Computer")
        .expect("player 1");
    let player2 = players
        .players
        .iter()
        .position(|p| p.name == b"Human")
        .expect("player 2");
    let player3 = players
        .players
        .iter()
        .position(|p| p.name == b"Ally")
        .expect("player 3");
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
    f(&mut list, &mut ctx, player1, player2, player3);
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn set_enemies(ctx: &mut NewObjectContext<'_>, a: usize, b: usize) {
    ctx.players.players[a]
        .relations
        .insert(b, Relationship::Enemies);
    ctx.players.players[b]
        .relations
        .insert(a, Relationship::Enemies);
}

fn set_allies(ctx: &mut NewObjectContext<'_>, a: usize, b: usize) {
    ctx.players.players[a]
        .relations
        .insert(b, Relationship::Allies);
    ctx.players.players[b]
        .relations
        .insert(a, Relationship::Allies);
}

fn attack_goal(list: &ObjectList, object: usize) -> Option<ObjectId> {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(state) => match &state.machine.as_ref()?.state {
            oxide_hour_logic::module::AiStateId::Attack(attack) => Some(attack.goal),
            _ => None,
        },
        _ => unreachable!("an AI module"),
    }
}

/// Disguise the truck as `model`'s controlling player through the real
/// `StealthUpdate::disguiseAsObject` entry point, then step until the
/// transition has made it disguised and stealthed.
fn disguise_as(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, truck: usize, model: usize) {
    stealth::disguise_as_object(list, ctx, truck, Some(model)).unwrap();
    for _ in 0..4 {
        update_objects(list, ctx).unwrap();
    }
    let status = &list.objects[truck].status;
    assert_ne!(
        status & oxide_hour_logic::death::status_bit("DISGUISED"),
        0,
        "the truck takes the look"
    );
    assert_ne!(
        status & oxide_hour_logic::death::status_bit("STEALTHED"),
        0,
        "the disguised truck is stealthed"
    );
}

/// Let the newly made hunter take its first idle mood scan over the
/// updated partition.
fn scan(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    partition::update(list, ctx).unwrap();
    // A module wakes on the frame after creation, so the first update
    // registers the hunter's AI and the second runs its idle mood scan.
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

#[test]
fn a_truck_disguised_as_an_enemy_is_acquired() {
    with_game(|list, ctx, player1, player2, _player3| {
        set_enemies(ctx, player1, player2);
        let truck = spawn(
            list,
            ctx,
            b"BombTruck",
            team(ctx, player2),
            [110.0, 100.0, 0.0],
        );
        let model = spawn(
            list,
            ctx,
            b"LookModel",
            team(ctx, player2),
            [1000.0, 1000.0, 0.0],
        );
        disguise_as(list, ctx, truck, model);
        let hunter = spawn(
            list,
            ctx,
            b"Hunter",
            team(ctx, player1),
            [100.0, 100.0, 0.0],
        );
        scan(list, ctx);

        assert_eq!(attack_goal(list, hunter), Some(list.objects[truck].id));
    });
}

#[test]
fn a_truck_disguised_as_an_ally_is_not_acquired_and_the_scan_is_ok() {
    with_game(|list, ctx, player1, player2, player3| {
        set_enemies(ctx, player1, player2);
        set_allies(ctx, player1, player3);
        let truck = spawn(
            list,
            ctx,
            b"BombTruck",
            team(ctx, player2),
            [110.0, 100.0, 0.0],
        );
        let model = spawn(
            list,
            ctx,
            b"LookModel",
            team(ctx, player3),
            [1000.0, 1000.0, 0.0],
        );
        disguise_as(list, ctx, truck, model);
        let hunter = spawn(
            list,
            ctx,
            b"Hunter",
            team(ctx, player1),
            [100.0, 100.0, 0.0],
        );
        scan(list, ctx);

        assert_eq!(attack_goal(list, hunter), None);
    });
}

#[test]
fn an_invalid_disguise_player_index_is_treated_as_allowed() {
    with_game(|list, ctx, player1, player2, _player3| {
        set_enemies(ctx, player1, player2);
        let truck = spawn(
            list,
            ctx,
            b"BombTruck",
            team(ctx, player2),
            [110.0, 100.0, 0.0],
        );
        let model = spawn(
            list,
            ctx,
            b"LookModel",
            team(ctx, player2),
            [1000.0, 1000.0, 0.0],
        );
        disguise_as(list, ctx, truck, model);
        // The original keeps a stale `m_disguised` with a null player
        // index, and `getNthPlayer(-1)` answers null, so the target is
        // still allowed.
        let truck_module = list.objects[truck]
            .modules
            .iter()
            .position(|m| {
                matches!(
                    m.state,
                    ModuleState::Stealth {
                        disguised: true,
                        ..
                    }
                )
            })
            .expect("a disguised stealth module");
        match &mut list.objects[truck].modules[truck_module].state {
            ModuleState::Stealth {
                disguise_as_player_index,
                ..
            } => *disguise_as_player_index = -1,
            _ => unreachable!("a stealth module"),
        }
        let hunter = spawn(
            list,
            ctx,
            b"Hunter",
            team(ctx, player1),
            [100.0, 100.0, 0.0],
        );
        scan(list, ctx);

        assert_eq!(attack_goal(list, hunter), Some(list.objects[truck].id));
    });
}

/// `StealthUpdate::isDisguised` is `m_disguiseAsTemplate != NULL`.
/// `disguiseAsObject(NULL)` clears the template and sets the player index to
/// 0 at once, while `m_disguised` and the `DISGUISED` status last until the
/// reveal's half point. Through that time the truck is not "disguised" to
/// `getAbleToAttackSpecificObject`, so nobody asks what player 0 is to the
/// attacker and the truck can be acquired.
#[test]
fn a_truck_dropping_its_disguise_is_acquired_before_the_look_goes() {
    with_game(|list, ctx, player1, player2, player3| {
        assert_ne!(player2, 0, "player 0 is no enemy of the hunter's");
        set_enemies(ctx, player1, player2);
        set_allies(ctx, player1, player3);
        let truck = spawn(
            list,
            ctx,
            b"BombTruck",
            team(ctx, player2),
            [110.0, 100.0, 0.0],
        );
        let model = spawn(
            list,
            ctx,
            b"LookModel",
            team(ctx, player3),
            [1000.0, 1000.0, 0.0],
        );
        disguise_as(list, ctx, truck, model);
        stealth::disguise_as_object(list, ctx, truck, None).unwrap();
        let hunter = spawn(
            list,
            ctx,
            b"Hunter",
            team(ctx, player1),
            [100.0, 100.0, 0.0],
        );
        scan(list, ctx);

        let state = list.objects[truck]
            .modules
            .iter()
            .find_map(|m| match m.state {
                ModuleState::Stealth {
                    disguise_as_template,
                    disguise_as_player_index,
                    disguised,
                    ..
                } => Some((disguise_as_template, disguise_as_player_index, disguised)),
                _ => None,
            })
            .expect("a stealth module");
        assert_eq!(state, (None, 0, true), "the look is still on");
        assert_ne!(
            list.objects[truck].status & oxide_hour_logic::death::status_bit("DISGUISED"),
            0
        );
        assert_eq!(attack_goal(list, hunter), Some(list.objects[truck].id));
    });
}

/// `PartitionFilterStealthedAndUndetected` hides a container whose riders
/// are all `STEALTH_GARRISON` only through the player it appears to belong
/// to, and `OpenContain::getApparentControllingPlayer` is NULL: only a
/// `GarrisonContain` answers. A transport (or a bike) whose only rider is a
/// stealthed one is acquired like any other vehicle.
#[test]
fn a_transport_holding_only_stealthed_riders_is_acquired() {
    with_game(|list, ctx, player1, player2, _player3| {
        set_enemies(ctx, player1, player2);
        let carrier = spawn(
            list,
            ctx,
            b"Carrier",
            team(ctx, player2),
            [110.0, 100.0, 0.0],
        );
        // The payload is made in the transport's first updates.
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        let riders = list.objects[carrier]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Transport(contain) => {
                    Some((contain.contained.len(), contain.stealth_units_contained))
                }
                _ => None,
            })
            .expect("a transport");
        assert_eq!(riders, (1, 1), "its one rider counts as stealthed");
        let hunter = spawn(
            list,
            ctx,
            b"Hunter",
            team(ctx, player1),
            [100.0, 100.0, 0.0],
        );
        scan(list, ctx);

        assert_eq!(attack_goal(list, hunter), Some(list.objects[carrier].id));
    });
}

/// The stealth module of a unit, given a grant as the GPS Scrambler gives
/// it (`StealthUpdate::receiveGrant`), then a frame for its update.
fn grant_stealth(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, unit: usize) {
    let module = list.objects[unit]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Stealth { .. }))
        .expect("a stealth module");
    stealth::receive_grant(list, ctx, unit, module, true, 0).unwrap();
    assert_ne!(
        list.objects[unit].status & oxide_hour_logic::death::status_bit("STEALTHED"),
        0
    );
}

/// `AIUpdateInterface::canAutoAcquireWhileStealthed`: a stealthed unit's
/// idle scan is vetoed unless its `AutoAcquireEnemiesWhenIdle` says
/// `Stealthed`, or its `StealthUpdate` is `GrantedBySpecialPower`
/// (`reference/ea-AIUpdate.cpp:4483-4488`). Retail 12-11-35 frame 22817:
/// Scorpion 6403, stealthed by a GPS Scrambler three frames before, drew
/// its mood check's offset and went on scanning.
#[test]
fn stealth_from_a_special_power_does_not_stop_the_idle_scan() {
    for (name, acquires) in [(&b"ScrambledHunter"[..], true), (b"HiddenHunter", false)] {
        with_game(|list, ctx, player1, player2, _player3| {
            set_enemies(ctx, player1, player2);
            let target = spawn(
                list,
                ctx,
                b"LookModel",
                team(ctx, player2),
                [110.0, 100.0, 0.0],
            );
            let hunter = spawn(list, ctx, name, team(ctx, player1), [100.0, 100.0, 0.0]);
            grant_stealth(list, ctx, hunter);
            scan(list, ctx);

            let goal = acquires.then(|| list.objects[target].id);
            assert_eq!(
                attack_goal(list, hunter),
                goal,
                "{}",
                String::from_utf8_lossy(name)
            );
        });
    }
}

/// `WeaponSet::getAbleToAttackSpecificObject`'s `sameOwnerForceAttack`: a
/// forced attack on a unit its own player controls is not stopped by that
/// unit's being stealthed and undetected; an unforced one is, and so is a
/// forced one on another player's unit.
#[test]
fn a_forced_attack_on_ones_own_stealthed_unit_ignores_its_stealth() {
    use oxide_hour_logic::ai::mood::{
        is_able_to_attack_specific_object, is_able_to_attack_specific_object_forced,
    };
    use oxide_hour_logic::death::status_bit;
    use oxide_hour_logic::module::CommandSource;
    with_game(|list, ctx, player1, player2, _player3| {
        set_enemies(ctx, player1, player2);
        let hunter = spawn(
            list,
            ctx,
            b"Hunter",
            team(ctx, player1),
            [100.0, 100.0, 0.0],
        );
        let own = spawn(
            list,
            ctx,
            b"Hunter",
            team(ctx, player1),
            [120.0, 100.0, 0.0],
        );
        let enemy = spawn(
            list,
            ctx,
            b"Hunter",
            team(ctx, player2),
            [100.0, 120.0, 0.0],
        );
        for unit in [own, enemy] {
            list.objects[unit].status |= status_bit("STEALTHED");
        }
        let script = CommandSource::Script;
        let able = |list: &ObjectList, ctx: &NewObjectContext<'_>, victim, forced| {
            is_able_to_attack_specific_object_forced(list, ctx, hunter, victim, script, forced)
                .unwrap()
        };
        assert!(!is_able_to_attack_specific_object(list, ctx, hunter, own, script).unwrap());
        assert!(!able(list, ctx, own, false));
        assert!(able(list, ctx, own, true));
        assert!(!able(list, ctx, enemy, true));
        // Once detected, the enemy may be attacked either way.
        list.objects[enemy].status |= status_bit("DETECTED");
        assert!(able(list, ctx, enemy, false));
    });
}

/// Order `rider` into `building` through `AIEnterState` and run until it is
/// held: the real `addToContain` and `onContaining`, so the building joins
/// the rider's team and can attack.
fn enter_garrison(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    building: usize,
    rider: usize,
) {
    use oxide_hour_logic::ai::moving::ai_enter;
    use oxide_hour_logic::module::CommandSource;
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

/// `PartitionFilterRejectBuildings::allow` takes a structure's player from
/// its contain's `getApparentControllingPlayer` before its own
/// (`reference/community-PartitionManager.cpp:5017-5027`). A neutral
/// building held only by an undetected stealth garrisoner appears to a
/// non-ally as its original, neutral team, so an idle scan rejects
/// it even though the building is now an enemy's and can attack; held by
/// an ordinary rider it is acquired. Retail Golden frame 56545: tank hunter
/// 17952's mood scan found nothing, its filters stopping at RejectBuildings
/// for TallTower02 (68), which held only Pathfinder 19217.
#[test]
fn a_neutral_building_hiding_a_stealth_garrison_is_not_acquired() {
    for (rider_name, acquired) in [(&b"SneakWalker"[..], false), (b"Walker", true)] {
        with_game(|list, ctx, player1, player2, _player3| {
            set_enemies(ctx, player1, player2);
            let neutral = team(ctx, 0);
            let bunker = spawn(list, ctx, b"Bunker", neutral, [160.0, 100.0, 0.0]);
            let rider = spawn(
                list,
                ctx,
                rider_name,
                team(ctx, player2),
                [160.0, 130.0, 0.0],
            );
            enter_garrison(list, ctx, bunker, rider);
            assert_eq!(list.objects[bunker].team, team(ctx, player2));
            let hunter = spawn(
                list,
                ctx,
                b"Hunter",
                team(ctx, player1),
                [100.0, 100.0, 0.0],
            );
            scan(list, ctx);

            let goal = acquired.then(|| list.objects[bunker].id);
            assert_eq!(
                attack_goal(list, hunter),
                goal,
                "{}",
                String::from_utf8_lossy(rider_name)
            );
        });
    }
}
