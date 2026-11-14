// The die modules whose `onDie` work is small enough to need no new update
// state: `NeutronBlastBehavior`, `FlightDeckBehavior`, and the names that
// never implemented `DieModuleInterface` (the Hijacker's and EMP's update
// modules) or have no logic in their die callback (the neutron missile's,
// which only clears a decal). The names without a ported die callback stay
// explicit errors.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::DEATH_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::destroy::destroy_object;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, AiStateId, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType};
use iron_dunes_logic::structure_topple::StructureToppleState;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::io::ErrorKind;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  AirborneTargetingHeight = 10
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object TestHijacker
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HijackerUpdate ModuleTag_Hijack
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object TestEmp
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = EMPUpdate ModuleTag_Emp
    Lifetime = 10
  End
  Geometry = SPHERE
  GeometryMajorRadius = 5
End
Object TestNeutronShell
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = NeutronBlastBehavior ModuleTag_Blast
    BlastRadius = 20
    AffectAirborne = No
    AffectAllies = No
  End
  Geometry = SPHERE
  GeometryMajorRadius = 5
End
Object TestInfantry
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object TestVehicle
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object TestVeteranVehicle
  KindOf = VEHICLE
  IsTrainable = Yes
  ExperienceValue = 5 5 5 5
  ExperienceRequired = 0 40 80 160
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object TestBike
  KindOf = VEHICLE CLIFF_JUMPER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 3
End
Object TestDrone
  KindOf = VEHICLE DRONE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 3
End
Object TestAirborne
  KindOf = VEHICLE AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object TestBunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    DamagePercentToUnits = 50
    IsEnclosingContainer = No
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object TestNeutronMissile
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = NeutronMissileUpdate ModuleTag_Missile
  End
  Geometry = SPHERE
  GeometryMajorRadius = 5
End
Object TestOverlord
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 2
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
End
Object TestTurret
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 1
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object TestChute
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ParachuteContain ModuleTag_Chute
  End
  Geometry = SPHERE
  GeometryMajorRadius = 5
End
Object TestHackVan
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = InternetHackContain ModuleTag_Contain
    Slots = 1
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object TestTransport
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 1
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object TestCollapse
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = StructureCollapseUpdate ModuleTag_Collapse
  End
  Geometry = BOX
  GeometryMajorRadius = 20
End
Object TestTopple
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = StructureToppleUpdate ModuleTag_Topple
  End
  Geometry = BOX
  GeometryMajorRadius = 20
End
Object TestCarrier
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = FlightDeckBehavior ModuleTag_Deck
    NumRunways = 1
    NumSpacesPerRunway = 3
    Runway1Spaces = R1S1 R1S2 R1S3
    ParkingCleanupPeriod = 1000
    HumanFollowPeriod = 3000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
End
Object TestPayloadCarrier
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = FlightDeckBehavior ModuleTag_Deck
    NumRunways = 1
    NumSpacesPerRunway = 1
    Runway1Spaces = R1S1
    PayloadTemplate = TestJet
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
End
Object TestJet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = JetAIUpdate ModuleTag_AI
    ReturnToBaseIdleTime = 1000000
  End
  Locomotor = SET_NORMAL Legs
  Locomotor = SET_TAXIING Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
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
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let human_team = players.players[human].default_team.expect("a team");
    let computer_team = players.players[computer].default_team.expect("a team");
    data.global_data.partition_cell_size = 20.0;
    let height_map = WorldHeightMap {
        width: 101,
        height: 101,
        data: vec![0; 101 * 101],
        boundaries: vec![(100, 100)],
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
    f(&mut list, &mut ctx, human_team, computer_team);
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

fn lethal(death: &str) -> DamageInfo {
    DamageInfo {
        damage_type: 0,
        death_type: DEATH_NAMES
            .iter()
            .position(|n| *n == death)
            .expect("a death type"),
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    }
}

fn ai_mut(list: &mut ObjectList, object: usize) -> &mut AiState {
    list.objects[object]
        .modules
        .iter_mut()
        .find_map(|m| match &mut m.state {
            ModuleState::Ai(state) => Some(state),
            _ => None,
        })
        .expect("an AI module")
}

fn ai(list: &ObjectList, object: usize) -> &AiState {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Ai(state) => Some(state),
            _ => None,
        })
        .expect("an AI module")
}

fn deck_mut(list: &mut ObjectList, carrier: usize) -> &mut iron_dunes_logic::module::FlightDeck {
    list.objects[carrier]
        .modules
        .iter_mut()
        .find_map(|m| match &mut m.state {
            ModuleState::Ai(state) => state.flight_deck.as_mut(),
            _ => None,
        })
        .expect("a flight deck")
}

fn jet_ai_mut(list: &mut ObjectList, jet: usize) -> &mut AiState {
    list.objects[jet]
        .modules
        .iter_mut()
        .find_map(|m| match &mut m.state {
            ModuleState::Ai(state) if state.jet.is_some() => Some(state),
            _ => None,
        })
        .expect("a jet")
}

#[test]
fn a_hijacker_update_object_dies_without_its_false_die_name() {
    with_game(|list, ctx, human_team, _| {
        let hijacker = spawn(list, ctx, b"TestHijacker", human_team, [20.0, 20.0, 0.0]);
        let result = attempt_damage(list, ctx, hijacker, &lethal("NORMAL"));
        assert!(
            !matches!(&result, Err(error) if error.kind() == ErrorKind::Unsupported),
            "HijackerUpdate has no DieModuleInterface, got {result:?}"
        );
        result.unwrap();
        assert!(list.objects[hijacker].effectively_dead);
        // The same callback runs for the object's destruction.
        destroy_object(list, ctx, hijacker).unwrap();
        assert!(list.objects_to_destroy.contains(&hijacker));
    });
}

#[test]
fn an_emp_update_effect_dies_without_its_false_die_name() {
    with_game(|list, ctx, human_team, _| {
        let emp = spawn(list, ctx, b"TestEmp", human_team, [20.0, 20.0, 0.0]);
        let result = attempt_damage(list, ctx, emp, &lethal("NORMAL"));
        assert!(
            !matches!(&result, Err(error) if error.kind() == ErrorKind::Unsupported),
            "EMPUpdate has no DieModuleInterface, got {result:?}"
        );
        result.unwrap();
        assert!(list.objects[emp].effectively_dead);
    });
}

#[test]
fn a_neutron_blast_kills_infantry_and_unmans_vehicles() {
    with_game(|list, ctx, human_team, computer_team| {
        let neutral = ctx.players.players[0]
            .default_team
            .expect("the neutral player's default team");
        let shell = spawn(
            list,
            ctx,
            b"TestNeutronShell",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let infantry = spawn(
            list,
            ctx,
            b"TestInfantry",
            computer_team,
            [110.0, 100.0, 0.0],
        );
        let vehicle = spawn(
            list,
            ctx,
            b"TestVehicle",
            computer_team,
            [100.0, 110.0, 0.0],
        );
        let ally = spawn(list, ctx, b"TestVehicle", human_team, [95.0, 100.0, 0.0]);
        let bike = spawn(list, ctx, b"TestBike", computer_team, [115.0, 100.0, 0.0]);
        let drone = spawn(list, ctx, b"TestDrone", computer_team, [100.0, 115.0, 0.0]);
        let airborne = spawn(
            list,
            ctx,
            b"TestAirborne",
            computer_team,
            [100.0, 90.0, 50.0],
        );
        list.objects[airborne].status |= status_bit("AIRBORNE_TARGET");
        // A non-idle state the blast must clear on the unmanned vehicle.
        ai_mut(list, vehicle).machine.as_mut().unwrap().state = AiStateId::Face {
            object: false,
            can_turn_in_place: false,
        };
        assert_eq!(list.objects[vehicle].team, computer_team);
        iron_dunes_logic::partition::update(list, ctx).unwrap();

        attempt_damage(list, ctx, shell, &lethal("NORMAL")).unwrap();

        // Infantry die outright.
        assert!(list.objects[infantry].effectively_dead);
        // Non-drone vehicles are left unmanned, idle and neutral.
        assert_ne!(list.objects[vehicle].disabled_mask & (1 << 5), 0);
        assert_eq!(list.objects[vehicle].team, neutral);
        assert!(ai(list, vehicle).is_idle());
        assert!(!list.objects[vehicle].effectively_dead);
        // A combat bike dies whole, and a drone is not a crewed vehicle.
        assert!(list.objects[bike].effectively_dead);
        assert!(!list.objects[drone].effectively_dead);
        assert_eq!(list.objects[drone].disabled_mask, 0);
        assert_eq!(list.objects[drone].team, computer_team);
        // Allies and the airborne take nothing.
        assert!(!list.objects[ally].effectively_dead);
        assert_eq!(list.objects[ally].disabled_mask, 0);
        assert_eq!(list.objects[ally].team, human_team);
        assert!(!list.objects[airborne].effectively_dead);
        assert_eq!(list.objects[airborne].disabled_mask, 0);
        assert_eq!(list.objects[airborne].team, computer_team);
    });
}

#[test]
fn a_neutron_blast_takes_an_unmanned_vehicles_veterancy() {
    with_game(|list, ctx, human_team, computer_team| {
        let shell = spawn(
            list,
            ctx,
            b"TestNeutronShell",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let vehicle = spawn(
            list,
            ctx,
            b"TestVeteranVehicle",
            computer_team,
            [100.0, 110.0, 0.0],
        );
        iron_dunes_logic::object::set_veterancy_level(list, vehicle, 1, ctx).unwrap();
        list.objects[vehicle].experience = 45;
        assert_eq!(list.objects[vehicle].veterancy_level, 1);
        iron_dunes_logic::partition::update(list, ctx).unwrap();

        attempt_damage(list, ctx, shell, &lethal("NORMAL")).unwrap();

        // `setDisabled(DISABLED_UNMANNED)` clears the pilot's veterancy with
        // `setExperienceAndLevel(0, FALSE)`, whichever way he dies. Retail
        // crafted f5: GLA Scorpion 16690 drops from veteran with 45 points to
        // regular, and its health from 2.49997 to 2.08331, at frame 36487
        // when a neutron shell lands.
        assert_ne!(list.objects[vehicle].disabled_mask & (1 << 5), 0);
        assert_eq!(list.objects[vehicle].veterancy_level, 0);
        assert_eq!(list.objects[vehicle].experience, 0);
    });
}

#[test]
fn a_neutron_blast_kills_the_riders_of_a_container() {
    with_game(|list, ctx, human_team, computer_team| {
        let shell = spawn(
            list,
            ctx,
            b"TestNeutronShell",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let bunker = spawn(list, ctx, b"TestBunker", computer_team, [110.0, 100.0, 0.0]);
        // Out of blast range, so only `killAllContained` can reach it.
        let rider = spawn(
            list,
            ctx,
            b"TestInfantry",
            computer_team,
            [500.0, 500.0, 0.0],
        );
        let module = list.objects[bunker]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Garrison(_)))
            .expect("a garrison");
        if let ModuleState::Garrison(state) = &mut list.objects[bunker].modules[module].state {
            state.contain.contained.push(rider);
        }
        list.objects[rider].contained_by = Some(bunker);
        iron_dunes_logic::partition::update(list, ctx).unwrap();

        attempt_damage(list, ctx, shell, &lethal("NORMAL")).unwrap();

        assert!(list.objects[rider].effectively_dead);
        assert!(list.objects[bunker]
            .modules
            .iter()
            .all(|m| !matches!(&m.state, ModuleState::Garrison(state)
                    if state.contain.contained.contains(&rider))));
        // The bunker is a structure, not a vehicle: it survives the blast.
        assert!(!list.objects[bunker].effectively_dead);
    });
}

#[test]
fn a_neutron_blast_kills_a_transports_riders_in_place() {
    with_game(|list, ctx, human_team, computer_team| {
        let shell = spawn(
            list,
            ctx,
            b"TestNeutronShell",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let transport = spawn(
            list,
            ctx,
            b"TestTransport",
            computer_team,
            [110.0, 100.0, 0.0],
        );
        // Out of blast range, so only `killAllContained` can reach it.
        let rider = spawn(list, ctx, b"TestInfantry", computer_team, [20.0, 20.0, 0.0]);
        let module = list.objects[transport]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Transport(_)))
            .expect("a transport");
        if let ModuleState::Transport(state) = &mut list.objects[transport].modules[module].state {
            state.contained.push(rider);
        }
        list.objects[rider].contained_by = Some(transport);
        iron_dunes_logic::partition::update(list, ctx).unwrap();

        attempt_damage(list, ctx, shell, &lethal("NORMAL")).unwrap();

        assert!(list.objects[rider].effectively_dead);
        // `killAllContained` erases the rider in place: the exit path would
        // have registered it again and moved it to the container first.
        assert_eq!(list.objects[rider].position, [20.0, 20.0, 0.0]);
        assert!(list.objects[transport]
            .modules
            .iter()
            .all(|m| !matches!(&m.state, ModuleState::Transport(state)
                    if state.contained.contains(&rider))));
    });
}

#[test]
fn a_neutron_blast_kills_an_internet_hack_containers_riders() {
    with_game(|list, ctx, human_team, computer_team| {
        let shell = spawn(
            list,
            ctx,
            b"TestNeutronShell",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let van = spawn(
            list,
            ctx,
            b"TestHackVan",
            computer_team,
            [110.0, 100.0, 0.0],
        );
        let rider = spawn(list, ctx, b"TestInfantry", computer_team, [20.0, 20.0, 0.0]);
        let module = list.objects[van]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Transport(_)))
            .expect("an internet hack container");
        if let ModuleState::Transport(state) = &mut list.objects[van].modules[module].state {
            state.contained.push(rider);
        }
        list.objects[rider].contained_by = Some(van);
        iron_dunes_logic::partition::update(list, ctx).unwrap();

        // `InternetHackContain` has no exit path of its own: reading it as
        // one used to stop the shell's whole `onDie`.
        let result = attempt_damage(list, ctx, shell, &lethal("NORMAL"));
        assert!(
            !matches!(&result, Err(error) if error.kind() == ErrorKind::Unsupported),
            "InternetHackContain's riders must be killed directly, got {result:?}"
        );
        result.unwrap();

        assert!(list.objects[rider].effectively_dead);
        assert!(!list.objects[van].effectively_dead);
    });
}

#[test]
fn a_neutron_blast_leaves_an_overlord_and_kills_only_its_redirected_riders() {
    with_game(|list, ctx, human_team, computer_team| {
        let shell = spawn(
            list,
            ctx,
            b"TestNeutronShell",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let overlord = spawn(
            list,
            ctx,
            b"TestOverlord",
            computer_team,
            [110.0, 100.0, 0.0],
        );
        // The turret and the overlord's own riders stay out of the blast, so
        // only the redirected contain's list can reach them.
        let turret = spawn(list, ctx, b"TestTurret", computer_team, [20.0, 20.0, 0.0]);
        let passenger = spawn(list, ctx, b"TestInfantry", computer_team, [20.0, 30.0, 0.0]);
        let own_rider = spawn(list, ctx, b"TestInfantry", computer_team, [20.0, 40.0, 0.0]);
        let overlord_module = list.objects[overlord]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Overlord(_)))
            .expect("an overlord container");
        if let ModuleState::Overlord(state) =
            &mut list.objects[overlord].modules[overlord_module].state
        {
            state.redirection_activated = true;
            state.contained.push(turret);
            state.contained.push(own_rider);
        }
        let turret_module = list.objects[turret]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Transport(_)))
            .expect("the turret's contain");
        if let ModuleState::Transport(state) =
            &mut list.objects[turret].modules[turret_module].state
        {
            state.contained.push(passenger);
        }
        list.objects[turret].contained_by = Some(overlord);
        list.objects[own_rider].contained_by = Some(overlord);
        list.objects[passenger].contained_by = Some(turret);
        // An overlord that is not redirecting kills none of its own.
        let plain = spawn(
            list,
            ctx,
            b"TestOverlord",
            computer_team,
            [115.0, 100.0, 0.0],
        );
        let plain_rider = spawn(list, ctx, b"TestInfantry", computer_team, [20.0, 50.0, 0.0]);
        let plain_module = list.objects[plain]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Overlord(_)))
            .expect("an overlord container");
        if let ModuleState::Overlord(state) = &mut list.objects[plain].modules[plain_module].state {
            state.contained.push(plain_rider);
        }
        list.objects[plain_rider].contained_by = Some(plain);
        iron_dunes_logic::partition::update(list, ctx).unwrap();

        attempt_damage(list, ctx, shell, &lethal("NORMAL")).unwrap();

        assert!(list.objects[passenger].effectively_dead);
        // `OverlordContain::killAllContained` does not kill its turret.
        assert!(!list.objects[turret].effectively_dead);
        assert!(!list.objects[own_rider].effectively_dead);
        assert!(!list.objects[overlord].effectively_dead);
        assert!(!list.objects[plain_rider].effectively_dead);
    });
}

#[test]
fn a_neutron_blast_kills_a_parachute_riders_of_a_chute() {
    with_game(|list, ctx, human_team, computer_team| {
        let shell = spawn(
            list,
            ctx,
            b"TestNeutronShell",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let chute = spawn(list, ctx, b"TestChute", computer_team, [110.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"TestInfantry", computer_team, [20.0, 20.0, 0.0]);
        let module = list.objects[chute]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::ParachuteContain(_)))
            .expect("a chute");
        if let ModuleState::ParachuteContain(state) = &mut list.objects[chute].modules[module].state
        {
            state.rider = Some(rider);
        }
        list.objects[rider].contained_by = Some(chute);
        iron_dunes_logic::partition::update(list, ctx).unwrap();

        attempt_damage(list, ctx, shell, &lethal("NORMAL")).unwrap();

        // A chute does not override `OpenContain::killAllContained`, so its
        // rider dies with it.
        assert!(list.objects[rider].effectively_dead);
    });
}

#[test]
fn a_neutron_blast_does_not_empty_a_non_redirecting_overlord() {
    with_game(|list, ctx, human_team, computer_team| {
        let shell = spawn(
            list,
            ctx,
            b"TestNeutronShell",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let overlord = spawn(
            list,
            ctx,
            b"TestOverlord",
            computer_team,
            [110.0, 100.0, 0.0],
        );
        let rider = spawn(list, ctx, b"TestInfantry", computer_team, [20.0, 20.0, 0.0]);
        let module = list.objects[overlord]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Overlord(_)))
            .expect("an overlord container");
        if let ModuleState::Overlord(state) = &mut list.objects[overlord].modules[module].state {
            state.contained.push(rider);
        }
        list.objects[rider].contained_by = Some(overlord);
        iron_dunes_logic::partition::update(list, ctx).unwrap();

        attempt_damage(list, ctx, shell, &lethal("NORMAL")).unwrap();

        assert!(!list.objects[rider].effectively_dead);
    });
}

#[test]
fn a_flight_deck_kills_the_jets_on_its_deck_unless_they_are_airborne_and_staying() {
    with_game(|list, ctx, human_team, _| {
        let carrier = spawn(list, ctx, b"TestCarrier", human_team, [100.0, 100.0, 0.0]);
        // The first update builds the deck's spaces; its second runs.
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        let parked = spawn(list, ctx, b"TestJet", human_team, [100.0, 100.0, 0.0]);
        // `isAboveTerrain() && !takeoffOrLanding` survives. EA keeps only
        // that case (FlightDeckBehavior.cpp:1063-1066), so a jet above the
        // terrain that *is* taking off or landing dies, though the
        // planner's acceptance note said otherwise.
        let staying = spawn(list, ctx, b"TestJet", human_team, [100.0, 130.0, 100.0]);
        // Anything else, including a jet taking off or landing, dies.
        let leaving = spawn(list, ctx, b"TestJet", human_team, [100.0, 160.0, 100.0]);
        list.objects[parked].producer = list.objects[carrier].id;
        list.objects[staying].producer = list.objects[carrier].id;
        list.objects[leaving].producer = list.objects[carrier].id;
        jet_ai_mut(list, leaving)
            .jet
            .as_mut()
            .unwrap()
            .takeoff_in_progress = true;
        let (parked_id, staying_id, leaving_id) = (
            list.objects[parked].id,
            list.objects[staying].id,
            list.objects[leaving].id,
        );
        {
            let deck = deck_mut(list, carrier);
            assert_eq!(deck.spaces.len(), 3);
            deck.spaces[0].object_in_space = parked_id;
            deck.spaces[1].object_in_space = staying_id;
            deck.spaces[2].object_in_space = leaving_id;
        }

        let result = attempt_damage(list, ctx, carrier, &lethal("NORMAL"));
        assert!(
            !matches!(&result, Err(error) if error.kind() == ErrorKind::Unsupported),
            "FlightDeckBehavior::onDie must be ported, got {result:?}"
        );
        result.unwrap();

        assert!(list.objects[parked].effectively_dead);
        assert!(!list.objects[staying].effectively_dead);
        assert!(list.objects[leaving].effectively_dead);
    });
}

#[test]
fn a_flight_deck_builds_its_spaces_and_kills_the_payload_on_death() {
    with_game(|list, ctx, human_team, _| {
        let before = list.objects.len();
        let carrier = spawn(
            list,
            ctx,
            b"TestPayloadCarrier",
            human_team,
            [100.0, 100.0, 0.0],
        );
        // `buildInfo` runs from the die callback, making the payload jet.
        attempt_damage(list, ctx, carrier, &lethal("NORMAL")).unwrap();

        assert_eq!(list.objects.len(), before + 2);
        let jet = (before..list.objects.len())
            .find(|&object| {
                ctx.things.templates[list.objects[object].template]
                    .name
                    .as_slice()
                    == b"TestJet"
            })
            .expect("the payload jet");
        assert!(list.objects[jet].effectively_dead);
    });
}

#[test]
fn a_neutron_missile_dies_quietly_while_the_ported_die_modules_run() {
    with_game(|list, ctx, human_team, _| {
        let missile = spawn(
            list,
            ctx,
            b"TestNeutronMissile",
            human_team,
            [0.0, 0.0, 0.0],
        );
        let result = attempt_damage(list, ctx, missile, &lethal("NORMAL"));
        assert!(
            !matches!(&result, Err(error) if error.kind() == ErrorKind::Unsupported),
            "NeutronMissileUpdate::onDie only clears a client decal, got {result:?}"
        );
        result.unwrap();
        assert!(list.objects[missile].effectively_dead);

        // StructureCollapseUpdate's die side is ported (tests/structure_collapse.rs).
        let collapse = spawn(list, ctx, b"TestCollapse", human_team, [40.0, 40.0, 0.0]);
        attempt_damage(list, ctx, collapse, &lethal("NORMAL")).unwrap();

        // StructureToppleUpdate's die side is ported
        // (tests/structure_topple_die.rs): it starts its dramatic pause.
        let topple = spawn(list, ctx, b"TestTopple", human_team, [40.0, 40.0, 0.0]);
        attempt_damage(list, ctx, topple, &lethal("NORMAL")).unwrap();
        let state = list.objects[topple]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::StructureTopple(state) => Some(state),
                _ => None,
            })
            .expect("a StructureToppleUpdate");
        assert_eq!(state.state, StructureToppleState::WaitingForToppleStart);
    });
}
