// `ChinookAIUpdate::update`: on every tenth frame, one with a victim lets its
// passengers join the attack. A rider with no victim of its own gets the
// Chinook's victim with `aiAttackObject(victim, 999, CMD_FROM_AI)`; a rider
// already attacking is left alone, and `PassengersAllowedToFire = No` stops
// the loop entirely, until a `PassengersFireUpgrade` sets the flag
// (`OpenContain::setPassengerAllowedToFire(TRUE)`), as the Battle Bunker
// upgrade does for the Infantry General's Helix in Golden.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
};
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::upgrade::on_build_complete;
use iron_dunes_logic::{partition, pathfind};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Upgrade Upgrade_BattleBunker
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Locomotor Rotor
  Surfaces = AIR
  Appearance = HOVER
  ZAxisBehavior = SURFACE_RELATIVE_HEIGHT
  PreferredHeight = 10
  PreferredHeightDamping = 0.5
  Speed = 60
  TurnRate = 360
  Acceleration = 600
  Lift = 1800
  Braking = 600
  SpeedLimitZ = 60
  AllowAirborneMotiveForce = Yes
End
Weapon Rifle
  AttackRange = 100.0
  PrimaryDamage = 5.0
End
Object Trooper
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryHeight = 6
End
Object Airlifter
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = ChinookAIUpdate ModuleTag_AI
    MaxBoxes = 2
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 300
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
    PassengersAllowedToFire = Yes
  End
  Behavior = InstantDeathBehavior ModuleTag_Die
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object SilentAirlifter
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = ChinookAIUpdate ModuleTag_AI
    MaxBoxes = 2
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 300
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
    PassengersAllowedToFire = No
  End
  Behavior = InstantDeathBehavior ModuleTag_Die
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object BunkerAirlifter
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = ChinookAIUpdate ModuleTag_AI
    MaxBoxes = 2
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 300
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
    PassengersAllowedToFire = No
  End
  Behavior = PassengersFireUpgrade ModuleTag_Bunker
    TriggeredBy = Upgrade_BattleBunker
  End
  Behavior = InstantDeathBehavior ModuleTag_Die
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object BunkerLab
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_BattleBunker
  End
  Geometry = BOX
  GeometryMajorRadius = 10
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
    players.players[human]
        .relations
        .insert(computer, Relationship::Enemies);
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
        // Keep the riders' idle mood from acquiring the target themselves:
        // only the Chinook's loop should start their attacks.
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

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    position: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

/// `TransportContain::addToContain`, as much as an integration test can
/// reach: the rider joins the transport's contained list and is marked as
/// inside it. The Chinook's container state is the one `contained_items`
/// reads.
fn contain(list: &mut ObjectList, ctx: &NewObjectContext<'_>, container: usize, rider: usize) {
    let module = list.objects[container]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Transport(_)))
        .expect("a transport");
    let ModuleState::Transport(contain) = &mut list.objects[container].modules[module].state else {
        unreachable!("a transport")
    };
    contain.contained.push(rider);
    list.objects[rider].contained_by = Some(container);
    list.objects[rider].contained_by_frame = ctx.frame;
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap()
}

fn ai_of(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiState {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

fn current_victim(list: &ObjectList, object: usize) -> ObjectId {
    ai_of(list, object).current_victim
}

fn set_current_victim(list: &mut ObjectList, object: usize, victim: ObjectId) {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    ai.current_victim = victim;
}

fn attack_goal(list: &ObjectList, object: usize) -> Option<ObjectId> {
    match ai_of(list, object).machine.as_ref().map(|m| &m.state) {
        Some(AiStateId::Attack(attack)) => Some(attack.goal),
        _ => None,
    }
}

fn weapon_max_shots(list: &ObjectList, object: usize) -> i32 {
    let current = list.objects[object].weapon_set.current;
    list.objects[object].weapon_set.weapons[current]
        .as_ref()
        .expect("a current weapon")
        .max_shot_count
}

/// The one update that runs at `ctx.frame == 1`, the tenth-frame loop's
/// first turn, after the game's frame 0 update.
fn frame(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

/// The rider's attack state is entered by the Chinook during frame 1. The
/// attack itself copies the machine goal into `current_victim` when it next
/// updates, which is the same frame if the rider updates after the Chinook
/// or the one after if it updates before.
fn run_until_the_rider_attacks(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    rider: usize,
) {
    frame(list, ctx);
    assert_eq!(ctx.frame, 1);
    frame(list, ctx);
    if current_victim(list, rider) == INVALID_ID {
        frame(list, ctx);
    }
}

/// A reachable Chinook victim: the first AI update runs `doInitIdleState`
/// at frame 1 and clears the current victim
/// (`reference/ea-AIStates.cpp:1335-1342,1386`), so set it afterwards and
/// advance to the next frame where the tenth-frame passenger loop runs
/// (`frame % 10 == 1`). The rider's attack copy may need the following
/// frame, as in [`run_until_the_rider_attacks`].
fn run_after_idle_init_until_the_rider_attacks(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    chinook: usize,
    rider: usize,
    victim: ObjectId,
) {
    // Frame 0, then frame 1 where the Chinook's first AI update runs the
    // idle init and clears the victim.
    frame(list, ctx);
    frame(list, ctx);
    set_current_victim(list, chinook, victim);
    while ctx.frame % 10 != 1 {
        frame(list, ctx);
    }
    frame(list, ctx);
    if current_victim(list, rider) == INVALID_ID {
        frame(list, ctx);
    }
}

#[test]
fn a_chinooks_victim_reaches_a_rider_with_no_victim() {
    with_game(|list, ctx, human, computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let enemy_team = ctx.players.players[computer].default_team.unwrap();
        let chinook = spawn(list, ctx, b"Airlifter", team, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Trooper", team, [100.0, 100.0, 0.0]);
        let enemy = spawn(list, ctx, b"Trooper", enemy_team, [160.0, 100.0, 0.0]);
        contain(list, ctx, chinook, rider);
        let enemy_id = list.objects[enemy].id;
        // The Chinook's first AI update runs the idle init and clears the
        // current victim (`reference/ea-AIStates.cpp:1335-1342,1386`); set
        // it afterwards, before the next `frame % 10 == 1` passenger loop.
        run_after_idle_init_until_the_rider_attacks(list, ctx, chinook, rider, enemy_id);

        assert_eq!(
            current_victim(list, rider),
            enemy_id,
            "the rider takes the Chinook's victim"
        );
        assert_eq!(attack_goal(list, rider), Some(enemy_id));
        assert_eq!(
            weapon_max_shots(list, rider),
            999,
            "aiAttackObject(victim, 999, CMD_FROM_AI)"
        );
        assert_eq!(current_victim(list, chinook), enemy_id);
        assert_eq!(list.objects[rider].contained_by, Some(chinook));
    });
}

#[test]
fn passengers_allowed_to_fire_no_leaves_the_rider_without_a_victim() {
    with_game(|list, ctx, human, computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let enemy_team = ctx.players.players[computer].default_team.unwrap();
        let chinook = spawn(list, ctx, b"SilentAirlifter", team, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Trooper", team, [100.0, 100.0, 0.0]);
        let enemy = spawn(list, ctx, b"Trooper", enemy_team, [160.0, 100.0, 0.0]);
        contain(list, ctx, chinook, rider);
        let enemy_id = list.objects[enemy].id;
        set_current_victim(list, chinook, enemy_id);

        // Frame 0, then the frame 1 loop, then a frame for the rider's own
        // attack update; there must be no attack at all.
        frame(list, ctx);
        assert_eq!(ctx.frame, 1);
        frame(list, ctx);
        frame(list, ctx);

        assert_eq!(current_victim(list, rider), INVALID_ID);
        assert_eq!(attack_goal(list, rider), None);
        assert_eq!(list.objects[rider].contained_by, Some(chinook));
    });
}

#[test]
fn a_rider_with_a_victim_keeps_it() {
    with_game(|list, ctx, human, computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let enemy_team = ctx.players.players[computer].default_team.unwrap();
        let chinook = spawn(list, ctx, b"Airlifter", team, [100.0, 100.0, 0.0]);
        let fresh = spawn(list, ctx, b"Trooper", team, [100.0, 100.0, 0.0]);
        let busy = spawn(list, ctx, b"Trooper", team, [100.0, 100.0, 0.0]);
        let enemy = spawn(list, ctx, b"Trooper", enemy_team, [160.0, 100.0, 0.0]);
        let other = spawn(list, ctx, b"Trooper", enemy_team, [220.0, 100.0, 0.0]);
        contain(list, ctx, chinook, fresh);
        contain(list, ctx, chinook, busy);
        let enemy_id = list.objects[enemy].id;
        let other_id = list.objects[other].id;
        set_current_victim(list, chinook, enemy_id);
        set_current_victim(list, busy, other_id);

        run_until_the_rider_attacks(list, ctx, fresh);

        assert_eq!(current_victim(list, fresh), enemy_id);
        assert_eq!(attack_goal(list, fresh), Some(enemy_id));
        assert_eq!(
            current_victim(list, busy),
            other_id,
            "a rider with its own victim is not retargeted"
        );
        assert_eq!(attack_goal(list, busy), None);
    });
}

#[test]
fn a_passengers_fire_upgrade_lets_the_riders_join_the_attack() {
    with_game(|list, ctx, human, computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let enemy_team = ctx.players.players[computer].default_team.unwrap();
        let chinook = spawn(list, ctx, b"BunkerAirlifter", team, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Trooper", team, [100.0, 100.0, 0.0]);
        let enemy = spawn(list, ctx, b"Trooper", enemy_team, [160.0, 100.0, 0.0]);
        let lab = spawn(list, ctx, b"BunkerLab", team, [400.0, 300.0, 0.0]);
        contain(list, ctx, chinook, rider);
        let enemy_id = list.objects[enemy].id;
        // The player's upgrade completes and the transport's
        // `PassengersFireUpgrade` overrides `PassengersAllowedToFire = No`.
        on_build_complete(list, lab, ctx).unwrap();
        run_after_idle_init_until_the_rider_attacks(list, ctx, chinook, rider, enemy_id);

        assert_eq!(
            current_victim(list, rider),
            enemy_id,
            "the upgraded transport's rider takes its victim"
        );
        assert_eq!(attack_goal(list, rider), Some(enemy_id));
        assert_eq!(list.objects[rider].contained_by, Some(chinook));
    });
}

#[test]
fn without_its_upgrade_the_bunker_transport_keeps_its_riders_quiet() {
    with_game(|list, ctx, human, computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let enemy_team = ctx.players.players[computer].default_team.unwrap();
        let chinook = spawn(list, ctx, b"BunkerAirlifter", team, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Trooper", team, [100.0, 100.0, 0.0]);
        let enemy = spawn(list, ctx, b"Trooper", enemy_team, [160.0, 100.0, 0.0]);
        contain(list, ctx, chinook, rider);
        let enemy_id = list.objects[enemy].id;
        run_after_idle_init_until_the_rider_attacks(list, ctx, chinook, rider, enemy_id);

        assert_eq!(current_victim(list, rider), INVALID_ID);
        assert_eq!(attack_goal(list, rider), None);
    });
}
