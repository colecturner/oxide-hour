// `AssaultTransportAIUpdate`'s member collection and `isAttackPointless`,
// and `RailedTransportAIUpdate`'s missing path end.
//
// `AssaultTransportAIUpdate::update` takes the contain interface's
// `getContainedItemsList`, whatever kind of container it is, and a transport
// that is attacking while every member (or none) is a new member is idled
// with `aiIdle(CMD_FROM_AI)` and returns before the base update.
// `RailedTransportAIUpdate::pickAndMoveToInitialLocation` asserts when no
// path end is found and follows the null waypoint, whose follow state fails
// into idle; the community guard leaves transit instead of reading
// `m_path[-1]`.
// References: reference/ea-AssaultTransportAIUpdate.h:83-110 (its .cpp is
// not pinned; the update and isAttackPointless described there are the
// source), reference/ea-RailedTransportAIUpdate.cpp:127-252,
// reference/community-RailedTransportAIUpdate.cpp:199-252.
//
// Values are the retail-shaped `ChinaVehicleTroopCrawler` and Redguard (or a
// garrison container for the other-container case). The railed transport
// carries a malformed waypoint (a NaN location), the only way the original's
// closest-end search finds no end; the assert path is what is exercised.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_enter;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiState, AssaultTransport, CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use oxide_hour_map::terrain_logic::Waypoint;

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
Object ChinaInfantryRedguard
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 120.0
    InitialHealth = 120.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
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
    ScatterNearbyOnExit = No
    AllowInsideKindOf = INFANTRY
    ExitDelay = 250
    NumberOfExitPaths = 3
    GoAggressiveOnExit = Yes
  End
  Geometry = BOX
  GeometryMajorRadius = 22.0
  GeometryMinorRadius = 9.0
  GeometryHeight = 13.0
  GeometryIsSmall = No
End
Object ChinaVehicleGarrisonCrawler
  KindOf = VEHICLE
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
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 8
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
  End
  Geometry = BOX
  GeometryMajorRadius = 22.0
  GeometryMinorRadius = 9.0
  GeometryHeight = 13.0
  GeometryIsSmall = No
End
Object ChinaVehicleHealCrawler
  KindOf = VEHICLE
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
  Behavior = HealContain ModuleTag_Contain
    ContainMax = 8
    AllowInsideKindOf = INFANTRY
    TimeForFullHeal = 100000
  End
  Geometry = BOX
  GeometryMajorRadius = 22.0
  GeometryMinorRadius = 9.0
  GeometryHeight = 13.0
  GeometryIsSmall = No
End
Object ChinaRailedTransport
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500.0
    InitialHealth = 500.0
  End
  Behavior = RailedTransportAIUpdate ModuleTag_NewAI
    PathPrefixName = Rail
  End
  Locomotor = SET_NORMAL TroopCrawlerLocomotor
  Geometry = BOX
  GeometryMajorRadius = 22.0
  GeometryMinorRadius = 9.0
  GeometryHeight = 13.0
  GeometryIsSmall = No
End
";

fn with_game<F>(ways: &[Waypoint], f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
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
        waypoints: ways,
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    let team = players.players[1].default_team.expect("the human's team");
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = ways;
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
        // Keep idle moods from looking for targets; only the transport's
        // own updates should change its membership.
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
    f(&mut list, &mut ctx, team);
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

/// Order a rider into a container and update until it is inside.
fn enter_into(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    rider: usize,
    container: usize,
) {
    let module = ai_module(list, rider);
    ai_enter(list, ctx, rider, module, container, CommandSource::Script)
        .expect("the rider is ordered into the container");
    for _ in 0..600 {
        update_objects(list, ctx).expect("the container and transport update");
        if list.objects[rider].contained_by == Some(container) {
            return;
        }
    }
    panic!("the rider did not enter the container");
}

/// `OBJECT_STATUS_IS_ATTACKING`.
const IS_ATTACKING: u128 = 1 << 23;

/// `isAttackPointless` returns true when the transport is attacking and its
/// members are all new (with none, the loop leaves it true). EA then calls
/// `aiIdle(CMD_FROM_AI)` and returns without the base update
/// (AssaultTransportAIUpdate.cpp:299-311,354-376).
#[test]
fn attacking_with_no_members_idles_the_transport() {
    with_game(&[], |list, ctx, team| {
        let crawler = spawn(
            list,
            ctx,
            b"ChinaVehicleTroopCrawler",
            team,
            [100.0, 100.0, 0.0],
        );
        for _ in 0..4 {
            update_objects(list, ctx).expect("the empty transport's first updates");
        }
        assert!(assault_state(list, crawler).members.is_empty());
        assert!(assault_state(list, crawler).new_occupants_are_new_members);

        list.objects[crawler].status |= IS_ATTACKING;
        update_objects(list, ctx)
            .expect("an assault transport attacking with no members idles, as the original");
        let state = ai_state(list, crawler);
        assert!(state.is_idle(), "{:?}", state.machine);
        assert_eq!(state.last_command_source, CommandSource::Ai);
        assert!(assault_state(list, crawler).members.is_empty());
    });
}

/// `AssaultTransportAIUpdate::update` takes `contain->getContainedItemsList`
/// from any contain module, not only `TransportContain`. A garrison rider
/// therefore joins the member list too (and, since the transport's first
/// update already set `m_newOccupantsAreNewMembers`, as a new member).
#[test]
fn a_garrison_container_supplies_the_transports_members() {
    with_game(&[], |list, ctx, team| {
        let crawler = spawn(
            list,
            ctx,
            b"ChinaVehicleGarrisonCrawler",
            team,
            [100.0, 100.0, 0.0],
        );
        for _ in 0..4 {
            update_objects(list, ctx).expect("the empty transport's first updates");
        }
        assert!(assault_state(list, crawler).new_occupants_are_new_members);

        let rider = spawn(
            list,
            ctx,
            b"ChinaInfantryRedguard",
            team,
            [140.0, 100.0, 0.0],
        );
        enter_into(list, ctx, rider, crawler);
        assert_eq!(list.objects[rider].contained_by, Some(crawler));
        update_objects(list, ctx).expect("the garrison rider joins the members");

        let members = &assault_state(list, crawler).members;
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].id, list.objects[rider].id);
        assert!(
            members[0].new_member,
            "joined after the first update, so a new member"
        );

        // Every member is new, so an attack is pointless here too.
        list.objects[crawler].status |= IS_ATTACKING;
        update_objects(list, ctx).expect("attacking with only new members idles");
        assert!(ai_state(list, crawler).is_idle());

        // `privateIdle` idles the contained rider too. The next update
        // therefore keeps it as a member instead of dropping and re-adding
        // it: a rider still commanded by the script would be removed.
        update_objects(list, ctx).expect("the idled rider stays a member");
        assert!(
            ai_state(list, rider).is_idle(),
            "{:?}",
            ai_state(list, rider).machine
        );
        assert_eq!(ai_state(list, rider).last_command_source, CommandSource::Ai);
        let members = &assault_state(list, crawler).members;
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].id, list.objects[rider].id);
    });
}

/// A contain whose list the port does not keep (here `HealContain`, whose
/// state is only `OpenContain`'s door) still answers
/// `getContainedItemsList`: `rider_list` falls back to the objects
/// contained by it in entry order, so the rider joins the members too.
#[test]
fn an_open_container_supplies_the_transports_members() {
    with_game(&[], |list, ctx, team| {
        let crawler = spawn(
            list,
            ctx,
            b"ChinaVehicleHealCrawler",
            team,
            [100.0, 100.0, 0.0],
        );
        for _ in 0..4 {
            update_objects(list, ctx).expect("the empty transport's first updates");
        }
        assert!(assault_state(list, crawler).new_occupants_are_new_members);
        assert!(list.objects[crawler]
            .modules
            .iter()
            .any(|m| matches!(m.state, ModuleState::OpenContain { .. })));

        let rider = spawn(
            list,
            ctx,
            b"ChinaInfantryRedguard",
            team,
            [140.0, 100.0, 0.0],
        );
        // A heal container only takes a wounded rider (as `canEnterObject`).
        let body = list.objects[rider].body.expect("a body");
        let ModuleState::ActiveBody(body) = &mut list.objects[rider].modules[body].state else {
            unreachable!("an ActiveBody")
        };
        body.current_health = 30.0;
        enter_into(list, ctx, rider, crawler);
        assert_eq!(list.objects[rider].contained_by, Some(crawler));
        update_objects(list, ctx).expect("the heal container's rider joins the members");

        let members = &assault_state(list, crawler).members;
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].id, list.objects[rider].id);
        assert!(members[0].new_member);
        assert!(members[0].healing, "under half health");
    });
}

/// `pickAndMoveToInitialLocation`'s closest-end search leaves the path
/// invalid when a NaN end defeats every distance comparison (the original
/// asserts here). Following the null waypoint fails into idle, and the
/// community guard leaves transit rather than reading `m_path[-1]`.
#[test]
fn a_railed_transport_with_no_path_end_does_not_error() {
    let life = |id: u32, name: &[u8], location: [f32; 3]| Waypoint {
        id,
        name: name.to_vec(),
        location,
        path_labels: [Vec::new(), Vec::new(), Vec::new()],
        bi_directional: false,
        links: Vec::new(),
    };
    let ways = [
        life(1, b"RailStart01", [0.0, 0.0, 0.0]),
        life(2, b"RailEnd01", [f32::NAN, 0.0, 0.0]),
    ];
    with_game(&ways, |list, ctx, team| {
        let train = spawn(list, ctx, b"ChinaRailedTransport", team, [50.0, 50.0, 0.0]);
        for _ in 0..4 {
            update_objects(list, ctx).expect("the railed transport's updates");
        }
        let railed = ai_state(list, train)
            .railed
            .as_ref()
            .expect("a railed transport's state");
        assert_eq!(railed.num_paths, 1);
        assert_eq!(railed.current_path, -1, "no end was the closest");
        assert!(!railed.in_transit, "the community guard leaves transit");
        assert!(ai_state(list, train).is_idle());
        assert_eq!(ai_state(list, train).last_command_source, CommandSource::Ai);
    });
}
