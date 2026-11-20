//! `PartitionFilterRejectBuildings` and `PartitionFilterStealthedAndUndetected`
//! through a live `EnemyNearUpdate` gate: a garrison's apparent controller and
//! ability to attack, a disguised `DISGUISER`'s look, and a garrison whose
//! riders are all stealthed.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::moving::ai_enter;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use iron_dunes_logic::stealth::disguise_as_object;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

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
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object Watcher
  KindOf = VEHICLE
  VisionRange = 60
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = EnemyNearUpdate ModuleTag_Near
    ScanDelayTime = 1000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
Object GarrisonBunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object Rifleman
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Weaponless
  KindOf = INFANTRY
  TransportSlotCount = 1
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
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object StealthRider
  KindOf = INFANTRY STEALTH_GARRISON
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object BombTruck
  KindOf = VEHICLE DISGUISER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
    DisguiseTransitionTime = 1
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 6
End
Object Decoy
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// The neutral player, a human and a computer, all America.
fn new_game() -> Game {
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
    Game {
        data,
        players,
        teams,
    }
}

/// A game on a flat 41x41 map, with the pathfinder and partition ready.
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
    // Every unused player defaults to `PlayerType::Computer`, so the
    // neutral player would match a type search; pick the named side.
    let computer = players
        .players
        .iter()
        .position(|p| p.name.as_slice() == b"Computer")
        .expect("the named computer player");
    assert_ne!(computer, 0);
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

fn near_module(list: &ObjectList, watcher: usize) -> usize {
    list.objects[watcher]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::EnemyNear { .. }))
        .expect("an EnemyNearUpdate")
}

/// Hold off the gate's scan while the scene is built.
fn hold_scan(list: &mut ObjectList, watcher: usize) {
    let module = near_module(list, watcher);
    if let ModuleState::EnemyNear {
        enemy_scan_delay, ..
    } = &mut list.objects[watcher].modules[module].state
    {
        *enemy_scan_delay = 100_000;
    }
}

fn scan_now(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, watcher: usize) -> bool {
    partition::update(list, ctx).unwrap();
    let module = near_module(list, watcher);
    if let ModuleState::EnemyNear {
        enemy_scan_delay, ..
    } = &mut list.objects[watcher].modules[module].state
    {
        *enemy_scan_delay = 0;
    }
    update_objects(list, ctx).unwrap();
    match &list.objects[watcher].modules[module].state {
        ModuleState::EnemyNear { enemy_near, .. } => *enemy_near,
        _ => unreachable!("an EnemyNearUpdate"),
    }
}

fn has_status(list: &ObjectList, object: usize, name: &str) -> bool {
    list.objects[object].status & status_bit(name) != 0
}

/// Order a unit in through `AIEnterState`, the way a player or script does,
/// and run until the container holds it. This is the real `addToContain` and
/// `onContaining`: the building joins the rider and can attack.
fn enter_garrison(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    building: usize,
    rider: usize,
) {
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    let module = pathfind::ai_module(list, rider).expect("an AI module");
    ai_enter(list, ctx, rider, module, building, CommandSource::Script).unwrap();
    for _ in 0..600 {
        update_objects(list, ctx).unwrap();
        if list.objects[rider].contained_by == Some(building) {
            return;
        }
    }
    panic!("the rider did not enter the garrison");
}

fn stealth_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Stealth { .. }))
        .expect("a StealthUpdate")
}

/// A stealthed, undetected ground unit is hidden in front of a human's gate.
#[test]
fn a_garrison_with_a_rifleman_is_acquired_without_an_unsupported_stop() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let watcher = spawn(list, ctx, b"Watcher", human_team, [100.0, 100.0, 0.0]);
        hold_scan(list, watcher);
        let bunker = spawn(
            list,
            ctx,
            b"GarrisonBunker",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        let rider = spawn(list, ctx, b"Rifleman", computer_team, [150.0, 100.0, 0.0]);
        enter_garrison(list, ctx, bunker, rider);

        assert_eq!(list.objects[rider].contained_by, Some(bunker));
        assert!(has_status(list, bunker, "CAN_ATTACK"));
        assert!(scan_now(list, ctx, watcher));
    });
}

/// An empty enemy garrison is not able to attack
/// (`Object::isAbleToAttack`), so a human does not acquire it as a building.
#[test]
fn an_empty_enemy_garrison_is_not_acquired() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let watcher = spawn(list, ctx, b"Watcher", human_team, [100.0, 100.0, 0.0]);
        hold_scan(list, watcher);
        spawn(
            list,
            ctx,
            b"GarrisonBunker",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        assert!(!scan_now(list, ctx, watcher));
    });
}

/// Retail's `GarrisonContain::onContaining` sets `OBJECT_STATUS_CAN_ATTACK`
/// on the building for every rider (`ea-GarrisonContain.cpp:1626`), and
/// `Object::isAbleToAttack` returns true for that status
/// (`ea-Object.cpp:3248-3250`). A weaponless rider is therefore still a
/// building its owner's enemies may acquire.
#[test]
fn a_garrison_with_a_weaponless_rider_still_can_attack() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let watcher = spawn(list, ctx, b"Watcher", human_team, [100.0, 100.0, 0.0]);
        hold_scan(list, watcher);
        let bunker = spawn(
            list,
            ctx,
            b"GarrisonBunker",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        let rider = spawn(list, ctx, b"Weaponless", computer_team, [150.0, 100.0, 0.0]);
        enter_garrison(list, ctx, bunker, rider);

        assert_eq!(list.objects[rider].contained_by, Some(bunker));
        assert!(has_status(list, bunker, "CAN_ATTACK"));
        assert!(scan_now(list, ctx, watcher));
    });
}

/// A neutral bunker's apparent controller is its original team while its
/// only rider is an undetected stealth unit; once that rider is detected
/// the current controller shows, and the container is visible.
#[test]
fn a_garrisons_apparent_controller_hides_undetected_riders() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        // The observer is also at war with the bunker's original team, so
        // the hidden apparent controller is what the stealth filter sees.
        set_enemies(ctx, human, 0);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let neutral_team = team(ctx, 0);
        assert_ne!(neutral_team, computer_team);
        let watcher = spawn(list, ctx, b"Watcher", human_team, [100.0, 100.0, 0.0]);
        hold_scan(list, watcher);
        let bunker = spawn(
            list,
            ctx,
            b"GarrisonBunker",
            neutral_team,
            [150.0, 100.0, 0.0],
        );
        assert_eq!(list.objects[bunker].team, neutral_team);
        let rider = spawn(
            list,
            ctx,
            b"StealthRider",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        enter_garrison(list, ctx, bunker, rider);

        assert_eq!(list.objects[rider].contained_by, Some(bunker));
        // The garrison joined its rider's team; its original team is still
        // the neutral one that `getApparentControllingPlayer` reports.
        assert_eq!(list.objects[bunker].team, computer_team);
        assert!(has_status(list, rider, "STEALTHED"));
        assert!(!has_status(list, rider, "DETECTED"));
        assert!(!scan_now(list, ctx, watcher));

        // `StealthUpdate`'s detection recalculates the garrison before the
        // filter runs; the port reads the same state live. Keep the
        // detection alive so the rider's own update leaves it set.
        let module = stealth_module(list, rider);
        let detection_end = ctx.frame.wrapping_add(100);
        let ModuleState::Stealth {
            detection_expires_frame,
            ..
        } = &mut list.objects[rider].modules[module].state
        else {
            unreachable!("a stealth module");
        };
        *detection_expires_frame = detection_end;
        list.objects[rider].status |= status_bit("DETECTED");

        assert!(scan_now(list, ctx, watcher));
    });
}

/// While a garrison's riders are hidden, a non-allied observer sees the team
/// it had before its first rider (`getApparentControllingPlayer`). The
/// observer's player treats both the original and the current team as
/// enemies, but its team is scripted as allied to the original neutral team:
/// the building filter therefore allows the garrison, and the stealth filter
/// must use the original team (not the current enemy one) so it is visible.
#[test]
fn a_hidden_garrison_appears_to_be_its_original_team() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        set_enemies(ctx, human, 0);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let neutral_team = team(ctx, 0);
        ctx.teams.teams[human_team]
            .team_relations
            .insert(neutral_team, Relationship::Allies);
        let watcher = spawn(list, ctx, b"Watcher", human_team, [100.0, 100.0, 0.0]);
        hold_scan(list, watcher);
        let bunker = spawn(
            list,
            ctx,
            b"GarrisonBunker",
            neutral_team,
            [150.0, 100.0, 0.0],
        );
        let rider = spawn(
            list,
            ctx,
            b"StealthRider",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        enter_garrison(list, ctx, bunker, rider);

        assert_eq!(list.objects[bunker].team, computer_team);
        assert!(has_status(list, rider, "STEALTHED"));
        assert!(!has_status(list, rider, "DETECTED"));
        // The original neutral team is the observer's team ally, so the
        // hidden garrison is not considered stealthed.
        assert!(scan_now(list, ctx, watcher));
    });
}

/// A stealthed, undetected bomb truck disguised as a friend is hidden; one
/// disguised as an enemy of the observer is visible.
#[test]
fn a_disguised_bomb_truck_is_hidden_only_as_a_friend() {
    let disguised = |as_enemy: bool| {
        with_game(move |list, ctx, human, computer| {
            set_enemies(ctx, human, computer);
            let human_team = team(ctx, human);
            let computer_team = team(ctx, computer);
            let watcher = spawn(list, ctx, b"Watcher", human_team, [100.0, 100.0, 0.0]);
            hold_scan(list, watcher);
            let decoy_team = if as_enemy { computer_team } else { human_team };
            let decoy = spawn(list, ctx, b"Decoy", decoy_team, [400.0, 400.0, 0.0]);
            let truck = spawn(list, ctx, b"BombTruck", computer_team, [150.0, 100.0, 0.0]);
            disguise_as_object(list, ctx, truck, Some(decoy)).unwrap();
            for _ in 0..5 {
                update_objects(list, ctx).unwrap();
            }
            assert!(has_status(list, truck, "STEALTHED"));
            assert!(has_status(list, truck, "DISGUISED"));
            assert_eq!(scan_now(list, ctx, watcher), as_enemy);
        });
    };
    disguised(false);
    disguised(true);
}

/// `Player::getRelationship` consults the player's own team override before
/// its relationship to the disguised player, so a bomb truck disguised as a
/// player the observer is normally allied with is exposed by a scripted
/// player-to-team override.
#[test]
fn a_player_to_team_override_decides_a_disguise() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        ctx.players.players[human]
            .team_relations
            .insert(human_team, Relationship::Enemies);
        let watcher = spawn(list, ctx, b"Watcher", human_team, [100.0, 100.0, 0.0]);
        hold_scan(list, watcher);
        let decoy = spawn(list, ctx, b"Decoy", human_team, [400.0, 400.0, 0.0]);
        let truck = spawn(list, ctx, b"BombTruck", computer_team, [150.0, 100.0, 0.0]);
        disguise_as_object(list, ctx, truck, Some(decoy)).unwrap();
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
        }
        assert!(has_status(list, truck, "STEALTHED"));
        assert!(has_status(list, truck, "DISGUISED"));
        assert!(scan_now(list, ctx, watcher));
    });
}

/// `EnemyNearUpdate::update` sets `MODELCONDITION_ENEMYNEAR` as an enemy
/// comes near and clears it as none is
/// (`EnemyNearUpdate.cpp:92-105`).
#[test]
fn an_enemy_coming_near_sets_and_clears_the_enemynear_condition() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let near = iron_dunes_logic::art::condition_bit("ENEMYNEAR");
        let watcher = spawn(list, ctx, b"Watcher", human_team, [100.0, 100.0, 0.0]);
        hold_scan(list, watcher);
        assert!(!scan_now(list, ctx, watcher));
        assert_eq!(list.objects[watcher].module_conditions & near, 0);
        let bunker = spawn(
            list,
            ctx,
            b"GarrisonBunker",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        let rider = spawn(list, ctx, b"Rifleman", computer_team, [150.0, 100.0, 0.0]);
        enter_garrison(list, ctx, bunker, rider);
        assert!(scan_now(list, ctx, watcher));
        assert_ne!(list.objects[watcher].module_conditions & near, 0);
        set_position(list, ctx, bunker, [3000.0, 3000.0, 0.0]).unwrap();
        assert!(!scan_now(list, ctx, watcher));
        assert_eq!(list.objects[watcher].module_conditions & near, 0);
    });
}
