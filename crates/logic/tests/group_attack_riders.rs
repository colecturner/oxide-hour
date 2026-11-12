// A team told to attack a unit orders a container's riders as well, through
// the contain state each kind keeps: an overlord's, transport's or garrison's
// list, a tunnel's shared system list, and an open container's contained
// objects.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::chase::ai_attack_position;
use iron_dunes_logic::ai::group::group_attack_object;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, AttackStage, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectId, ObjectList};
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
  ProductionVeterancyLevel = Rifleman VETERAN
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
Locomotor Tracks
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TREADS
End
Weapon TankGun
  AttackRange = 100.0
  PrimaryDamage = 20.0
End
Weapon GattlingGun
  AttackRange = 100.0
  PrimaryDamage = 5.0
End
Weapon Rifle
  AttackRange = 100.0
  PrimaryDamage = 5.0
End
Weapon AntiAirGun
  AttackRange = 100.0
  PrimaryDamage = 5.0
  AntiGround = No
  AntiAirborneVehicle = Yes
End
Object ChinaTankOverlord
  KindOf = VEHICLE SELECTABLE
  TransportSlotCount = 3
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PassengersAllowedToFire = Yes
    PayloadTemplateName = ChinaTankOverlordGattlingCannon
    PayloadTemplateName = ChinaTankOverlordGattlingCannon
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Tracks
  WeaponSet
    Weapon = PRIMARY TankGun
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object LoadedOverlord
  KindOf = VEHICLE SELECTABLE
  TransportSlotCount = 3
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PassengersAllowedToFire = Yes
    PayloadTemplateName = ChinaTankOverlordAntiAir
    PayloadTemplateName = ChinaTankOverlordGattlingCannon
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Tracks
  WeaponSet
    Weapon = PRIMARY TankGun
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object ChinaTankOverlordGattlingCannon
  KindOf = PORTABLE_STRUCTURE SELECTABLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  WeaponSet
    Weapon = PRIMARY GattlingGun
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryHeight = 3
End
Object CannonCarrier
  KindOf = VEHICLE SELECTABLE
  TransportSlotCount = 3
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PassengersAllowedToFire = Yes
    PayloadTemplateName = ArmedCannon
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Tracks
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object ArmedCannon
  KindOf = PORTABLE_STRUCTURE CAN_ATTACK SELECTABLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  WeaponSet
    Weapon = PRIMARY GattlingGun
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryHeight = 3
End
Object ChinaTankOverlordAntiAir
  KindOf = PORTABLE_STRUCTURE SELECTABLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  WeaponSet
    Weapon = PRIMARY AntiAirGun
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryHeight = 3
End
Object TroopCarrier
  KindOf = VEHICLE SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
    PassengersAllowedToFire = Yes
    InitialPayload = Rifleman 1
  End
  Behavior = TransportAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL Tracks
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object PlainCarrier
  KindOf = VEHICLE SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
    PassengersAllowedToFire = Yes
    InitialPayload = Rifleman 1
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Tracks
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object Rifleman
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Tunnel
  KindOf = STRUCTURE SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TunnelContain ModuleTag_Contain
    PassengersAllowedToFire = Yes
    TimeForFullHeal = 5000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 5
End
Object EmptyTunnel
  KindOf = STRUCTURE SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TunnelContain ModuleTag_Contain
    PassengersAllowedToFire = Yes
    TimeForFullHeal = 5000
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  WeaponSet
    Weapon = PRIMARY TankGun
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 5
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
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
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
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
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn overlord_riders(list: &ObjectList, container: usize) -> Vec<usize> {
    list.objects[container]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Overlord(contain) => Some(contain.contained.clone()),
            _ => None,
        })
        .expect("an overlord")
}

/// `TunnelContain::addToContain`, as much as an integration test can reach:
/// the rider is marked contained by the tunnel and joins the player's shared
/// tunnel tracker, whose list `TunnelContain::getContainedItemsList` returns.
fn contain_in_tunnel(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    tunnel: usize,
    rider: usize,
) {
    list.objects[rider].contained_by = Some(tunnel);
    ctx.players.players[player]
        .tunnel_system
        .as_mut()
        .expect("a tunnel system")
        .contained
        .push(rider);
}

fn attack_goal(list: &ObjectList, object: usize) -> Option<ObjectId> {
    let module = pathfind::ai_module(list, object)?;
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        return None;
    };
    match ai.machine.as_ref().map(|m| &m.state) {
        Some(AiStateId::Attack(attack)) => Some(attack.goal),
        _ => None,
    }
}

fn attack_stage(list: &ObjectList, object: usize) -> Option<AttackStage> {
    let module = pathfind::ai_module(list, object)?;
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        return None;
    };
    match ai.machine.as_ref().map(|m| &m.state) {
        Some(AiStateId::Attack(attack)) => Some(attack.stage),
        _ => None,
    }
}

fn is_aiming(list: &ObjectList, object: usize) -> bool {
    matches!(
        attack_stage(list, object),
        Some(AttackStage::Aim | AttackStage::Approach)
    )
}

#[test]
fn an_overlords_two_riders_and_the_overlord_attack_the_same_unit() {
    with_game(|list, ctx, human, computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let enemy = ctx.players.players[computer].default_team.unwrap();
        let overlord = spawn(list, ctx, b"ChinaTankOverlord", team, [0.0; 3]);
        let victim = spawn(list, ctx, b"Rifleman", enemy, [60.0, 0.0, 0.0]);
        let riders = overlord_riders(list, overlord);
        assert_eq!(riders.len(), 2);
        for &rider in &riders {
            assert_eq!(list.objects[rider].contained_by, Some(overlord));
        }
        let id = list.objects[victim].id;

        group_attack_object(list, ctx, &[overlord], victim, -1, CommandSource::Script).unwrap();

        for &rider in &riders {
            assert_eq!(attack_goal(list, rider), Some(id));
            assert!(is_aiming(list, rider));
        }
        assert_eq!(attack_goal(list, overlord), Some(id));
        assert!(is_aiming(list, overlord));
    });
}

#[test]
fn a_tunnels_rider_attacks_and_stays_inside() {
    with_game(|list, ctx, human, computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let enemy = ctx.players.players[computer].default_team.unwrap();
        let tunnel = spawn(list, ctx, b"Tunnel", team, [0.0; 3]);
        let rider = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        contain_in_tunnel(list, ctx, human, tunnel, rider);
        let victim = spawn(list, ctx, b"Rifleman", enemy, [60.0, 0.0, 0.0]);
        let id = list.objects[victim].id;

        group_attack_object(list, ctx, &[tunnel], victim, -1, CommandSource::Script).unwrap();

        assert_eq!(attack_goal(list, rider), Some(id));
        assert!(is_aiming(list, rider));
        assert_eq!(list.objects[rider].contained_by, Some(tunnel));
    });
}

#[test]
fn a_tunnels_order_reaches_the_other_tunnels_riders_in_tracker_order() {
    with_game(|list, ctx, human, computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let enemy = ctx.players.players[computer].default_team.unwrap();
        let tunnel = spawn(list, ctx, b"Tunnel", team, [0.0; 3]);
        let other = spawn(list, ctx, b"Tunnel", team, [40.0, 0.0, 0.0]);
        let in_tunnel = spawn(list, ctx, b"Rifleman", team, [40.0, 0.0, 0.0]);
        let in_other = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        // A player's tunnels share one tracker. Put the other tunnel's rider in
        // first so tracker order is not object order.
        contain_in_tunnel(list, ctx, human, other, in_other);
        contain_in_tunnel(list, ctx, human, tunnel, in_tunnel);
        let victim = spawn(list, ctx, b"Rifleman", enemy, [60.0, 0.0, 0.0]);
        let id = list.objects[victim].id;

        group_attack_object(list, ctx, &[tunnel], victim, -1, CommandSource::Script).unwrap();

        assert_eq!(attack_goal(list, in_tunnel), Some(id));
        assert_eq!(attack_goal(list, in_other), Some(id));
        assert!(is_aiming(list, in_tunnel));
        assert!(is_aiming(list, in_other));
        assert_eq!(list.objects[in_tunnel].contained_by, Some(tunnel));
        assert_eq!(list.objects[in_other].contained_by, Some(other));
        // `getContainedItemsList` returns the shared list; the order is its
        // push order, not the object index order.
        assert_eq!(
            ctx.players.players[human]
                .tunnel_system
                .as_ref()
                .unwrap()
                .contained,
            [in_other, in_tunnel]
        );
    });
}

#[test]
fn an_empty_container_attacks_the_unit_itself() {
    with_game(|list, ctx, human, computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let enemy = ctx.players.players[computer].default_team.unwrap();
        let tunnel = spawn(list, ctx, b"EmptyTunnel", team, [0.0; 3]);
        assert!(list.objects.iter().all(|o| o.contained_by != Some(tunnel)));
        let victim = spawn(list, ctx, b"Rifleman", enemy, [60.0, 0.0, 0.0]);
        let id = list.objects[victim].id;

        group_attack_object(list, ctx, &[tunnel], victim, -1, CommandSource::Script).unwrap();

        assert_eq!(attack_goal(list, tunnel), Some(id));
        assert!(is_aiming(list, tunnel));
    });
}

#[test]
fn riders_that_cannot_target_the_unit_are_skipped() {
    with_game(|list, ctx, human, computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let enemy = ctx.players.players[computer].default_team.unwrap();
        let overlord = spawn(list, ctx, b"LoadedOverlord", team, [0.0; 3]);
        let riders = overlord_riders(list, overlord);
        assert_eq!(riders.len(), 2);
        let (anti_air, gattling) = (riders[0], riders[1]);
        assert!(pathfind::ai_module(list, anti_air).is_some());
        let victim = spawn(list, ctx, b"Rifleman", enemy, [60.0, 0.0, 0.0]);
        let id = list.objects[victim].id;

        group_attack_object(list, ctx, &[overlord], victim, -1, CommandSource::Script).unwrap();

        assert_eq!(attack_goal(list, anti_air), None);
        assert_eq!(attack_goal(list, gattling), Some(id));
        assert!(is_aiming(list, gattling));
        assert_eq!(attack_goal(list, overlord), Some(id));
    });
}

fn transport_riders(list: &ObjectList, container: usize) -> Vec<usize> {
    list.objects[container]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Transport(contain) => Some(contain.contained.clone()),
            _ => None,
        })
        .expect("a transport")
}

fn last_command_source(list: &ObjectList, object: usize) -> CommandSource {
    let module = pathfind::ai_module(list, object).expect("an AI module");
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.last_command_source
}

/// `TransportAIUpdate::privateAttackObject` gives a player's or a script's
/// attack order to every passenger of a container that lets them fire,
/// before its own attack and with no test of whether the passenger can
/// attack the target (`reference/ea-TransportAIUpdate.cpp:67-106`). The
/// group's own loop over a container's riders skips one that is out of
/// range (`getAbleToAttackSpecificObject` is `ATTACKRESULT_INVALID_SHOT` for
/// a contained object with no weapon in range), so only the transport's AI
/// reaches such a rider; a plain `AIUpdateInterface` container's rider keeps
/// its last command. Retail 00-41-30 frame 15080: a Troop Crawler ordered
/// onto a distant Tomahawk passed the order to its eight riders, whose
/// attacks ended as they entered and drew eight idle delays.
#[test]
fn a_transport_passes_a_players_attack_order_to_riders_out_of_range() {
    with_game(|list, ctx, human, computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let enemy = ctx.players.players[computer].default_team.unwrap();
        let carrier = spawn(list, ctx, b"TroopCarrier", team, [0.0; 3]);
        let plain = spawn(list, ctx, b"PlainCarrier", team, [0.0, 200.0, 0.0]);
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        let rider = transport_riders(list, carrier)[0];
        let plain_rider = transport_riders(list, plain)[0];
        assert_eq!(list.objects[rider].contained_by, Some(carrier));
        assert_eq!(last_command_source(list, rider), CommandSource::Ai);
        let victim = spawn(list, ctx, b"Rifleman", enemy, [600.0, 0.0, 0.0]);

        group_attack_object(
            list,
            ctx,
            &[carrier, plain],
            victim,
            -1,
            CommandSource::Player,
        )
        .unwrap();

        assert_eq!(last_command_source(list, rider), CommandSource::Player);
        assert_eq!(last_command_source(list, plain_rider), CommandSource::Ai);
        assert_eq!(list.objects[rider].contained_by, Some(carrier));

        // An order from the AI itself stays with the transport.
        let other = spawn(list, ctx, b"TroopCarrier", team, [0.0, 400.0, 0.0]);
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        let other_rider = transport_riders(list, other)[0];
        group_attack_object(list, ctx, &[other], victim, -1, CommandSource::Ai).unwrap();
        assert_eq!(last_command_source(list, other_rider), CommandSource::Ai);
    });
}

fn is_attacking(list: &ObjectList, object: usize) -> bool {
    let module = pathfind::ai_module(list, object).expect("an AI");
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    matches!(
        ai.machine.as_ref().map(|m| &m.state),
        Some(AiStateId::Attack(_))
    )
}

/// A rider that can attack (`PORTABLE_STRUCTURE` and `CAN_ATTACK`) chases
/// in a `ContinueState` whose one condition, `inWeaponRangeObject`, holds
/// with no goal object. Told to attack a position out of range, it goes
/// from aim to the chase and straight back until `friend_checkForTransitions`
/// reaches its depth limit and the attack fails, the same frame. In
/// 05-01-50 at frame 19539 a Spectre gunship's gattling went idle like
/// this when told to strafe a spot beyond its range.
#[test]
fn a_rider_told_to_attack_a_position_out_of_range_gives_up_at_once() {
    with_game(|list, ctx, human, _| {
        let team = ctx.players.players[human].default_team.unwrap();
        let carrier = spawn(list, ctx, b"CannonCarrier", team, [0.0; 3]);
        let rider = overlord_riders(list, carrier)[0];
        let module = pathfind::ai_module(list, rider).unwrap();

        ai_attack_position(
            list,
            ctx,
            rider,
            module,
            [50.0, 0.0, 0.0],
            -1,
            CommandSource::Ai,
        )
        .unwrap();
        assert!(is_attacking(list, rider), "in range, it attacks");

        ai_attack_position(
            list,
            ctx,
            rider,
            module,
            [400.0, 0.0, 0.0],
            -1,
            CommandSource::Ai,
        )
        .unwrap();
        assert!(!is_attacking(list, rider), "out of range, the attack fails");
    });
}
