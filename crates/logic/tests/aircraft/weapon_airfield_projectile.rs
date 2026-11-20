// `WeaponTemplate::shouldProjectileCollideWith`'s airfield special case: a
// projectile aimed at a plane that has a space reserved at an `FS_AIRFIELD`
// passes through the airfield's invisible geometry
// (reference/ea-Weapon.cpp:703-724). `ParkingPlaceBehavior::hasReservedSpace`
// is true only with built info, a real id, and a space holding that id
// (reference/ea-ParkingPlaceBehavior.cpp:222-232).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
use iron_dunes_logic::ai::chase::ai_attack_position;
use iron_dunes_logic::body::{self, BodyGlobals};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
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
End
Locomotor Legs
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Surfaces = GROUND
End
Weapon AirfieldGun
  AttackRange = 300.0
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 5.0
  SecondaryDamage = 0.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 150.0
  DelayBetweenShots = 100000
  ClipSize = 0
  ProjectileObject = Shell
  RadiusDamageAffects = ENEMIES
End
Object Shell
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Behavior = DumbProjectileBehavior ModuleTag_Dumb
    FirstHeight = 1.0
    SecondHeight = 1.0
    FirstPercentIndent = 30%
    SecondPercentIndent = 60%
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object Attacker
  KindOf = VEHICLE
  VisionRange = 300.0
  WeaponSet
    Weapon = PRIMARY AirfieldGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 8.0
End
Object Airfield
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = No
  End
  Geometry = BOX
  GeometryMajorRadius = 40.0
  GeometryMinorRadius = 20.0
  GeometryHeight = 20.0
End
Object Carrier
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = FlightDeckBehavior ModuleTag_Deck
    NumRunways = 1
    NumSpacesPerRunway = 1
    Runway1Spaces = Space1
    HealAmountPerSecond = 30
    ParkingCleanupPeriod = 3000
  End
  Geometry = BOX
  GeometryMajorRadius = 40.0
  GeometryMinorRadius = 20.0
  GeometryHeight = 20.0
End
Object BareAirfield
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 40.0
  GeometryMinorRadius = 20.0
  GeometryHeight = 20.0
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 40.0
  GeometryMinorRadius = 20.0
  GeometryHeight = 20.0
End
Object Fighter
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 4.0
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
    players.players[computer]
        .relations
        .insert(human, Relationship::Enemies);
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
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI")
}

fn health(list: &ObjectList, object: usize) -> f32 {
    body::health(&list.objects[object])
}

fn parking_module(list: &ObjectList, airfield: usize) -> usize {
    list.objects[airfield]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::ParkingPlace(_)))
        .expect("a parking place")
}

/// Build the parking place's spaces as its own update does, then stop.
fn build_airfield(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    name: &[u8],
    pos: [f32; 3],
) -> (usize, usize) {
    let airfield = spawn(list, ctx, name, team, pos);
    let module = parking_module(list, airfield);
    for _ in 0..8 {
        update_objects(list, ctx).unwrap();
        let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[module].state else {
            unreachable!("a parking place");
        };
        if state.got_info {
            return (airfield, module);
        }
    }
    panic!("the parking place never built its info");
}

/// `ParkingPlaceBehavior` holds `jet` in its first space. The exit flag is
/// set too: `hasReservedSpace` reads only `m_objectInSpace`, so it must not
/// matter.
fn park(list: &mut ObjectList, airfield: usize, module: usize, jet: usize) {
    let jet_id = list.objects[jet].id;
    let ModuleState::ParkingPlace(state) = &mut list.objects[airfield].modules[module].state else {
        unreachable!("a parking place");
    };
    state.spaces[0].object_in_space = jet_id;
    state.spaces[0].reserved_for_exit = true;
}

fn carrier_module(list: &ObjectList, carrier: usize) -> usize {
    list.objects[carrier]
        .modules
        .iter()
        .position(|m| matches!(&m.state, ModuleState::Ai(ai) if ai.flight_deck.is_some()))
        .expect("a flight deck")
}

/// Build the flight deck's spaces as its own update does, then stop.
fn build_carrier(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    pos: [f32; 3],
) -> (usize, usize) {
    let carrier = spawn(list, ctx, b"Carrier", team, pos);
    let module = carrier_module(list, carrier);
    for _ in 0..8 {
        update_objects(list, ctx).unwrap();
        let ModuleState::Ai(ai) = &list.objects[carrier].modules[module].state else {
            unreachable!("an AI module");
        };
        if ai.flight_deck.as_ref().is_some_and(|deck| deck.got_info) {
            return (carrier, module);
        }
    }
    panic!("the flight deck never built its info");
}

/// `FlightDeckBehavior` holds `jet` in its first space.
fn park_on_deck(list: &mut ObjectList, carrier: usize, module: usize, jet: usize) {
    let jet_id = list.objects[jet].id;
    let ModuleState::Ai(ai) = &mut list.objects[carrier].modules[module].state else {
        unreachable!("an AI module");
    };
    let deck = ai.flight_deck.as_mut().expect("a flight deck");
    deck.spaces[0].object_in_space = jet_id;
}

fn shell(list: &ObjectList, ctx: &NewObjectContext<'_>, attacker: usize) -> Option<usize> {
    let shell = template(ctx, b"Shell");
    list.objects.iter().position(|o| {
        o.id != INVALID_ID && o.template == shell && o.producer == list.objects[attacker].id
    })
}

fn attack_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    attacker: usize,
    victim: usize,
) {
    ai_attack_object_with_max_shots(
        list,
        ctx,
        attacker,
        ai_module(list, attacker),
        victim,
        i32::MAX,
        CommandSource::Script,
    )
    .unwrap();
}

#[test]
fn a_projectile_passes_a_reserved_airfield_and_damages_its_parked_plane() {
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let (airfield, module) =
            build_airfield(list, ctx, theirs, b"Airfield", [300.0, 100.0, 0.0]);
        let jet = spawn(list, ctx, b"Fighter", theirs, [300.0, 100.0, 0.0]);
        park(list, airfield, module, jet);
        let attacker = spawn(list, ctx, b"Attacker", mine, [100.0, 100.0, 0.0]);
        attack_object(list, ctx, attacker, jet);

        let mut fired = false;
        for _ in 0..160 {
            update_objects(list, ctx).unwrap();
            fired |= shell(list, ctx, attacker).is_some();
            if health(list, jet) < 100.0 {
                break;
            }
        }
        assert!(fired, "the attack fired a projectile");
        assert_eq!(
            health(list, jet),
            90.0,
            "the projectile passed the airfield and hit its reserved plane"
        );
        // A failure to pass the airfield detonates on its near edge, forty
        // units from the plane and outside the five-unit blast.
    });
}

#[test]
fn a_projectile_passes_a_flight_deck_and_damages_its_parked_plane() {
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let (carrier, module) = build_carrier(list, ctx, theirs, [300.0, 100.0, 0.0]);
        let jet = spawn(list, ctx, b"Fighter", theirs, [300.0, 100.0, 0.0]);
        park_on_deck(list, carrier, module, jet);
        let attacker = spawn(list, ctx, b"Attacker", mine, [100.0, 100.0, 0.0]);
        attack_object(list, ctx, attacker, jet);

        let mut fired = false;
        for _ in 0..160 {
            update_objects(list, ctx).unwrap();
            fired |= shell(list, ctx, attacker).is_some();
            if health(list, jet) < 100.0 {
                break;
            }
        }
        assert!(fired, "the attack fired a projectile");
        assert_eq!(
            health(list, jet),
            90.0,
            "FlightDeckBehavior exposes the parking interface too"
        );
    });
}

#[test]
fn a_projectile_hits_an_airfield_whose_space_does_not_hold_the_victim() {
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let (airfield, _) = build_airfield(list, ctx, theirs, b"Airfield", [300.0, 100.0, 0.0]);
        // The airfield has built spaces, but none holds the plane.
        let jet = spawn(list, ctx, b"Fighter", theirs, [300.0, 100.0, 0.0]);
        let attacker = spawn(list, ctx, b"Attacker", mine, [100.0, 100.0, 0.0]);
        attack_object(list, ctx, attacker, jet);

        let mut fired = false;
        for _ in 0..160 {
            update_objects(list, ctx).unwrap();
            fired |= shell(list, ctx, attacker).is_some();
            if health(list, airfield) < 100.0 {
                break;
            }
        }
        assert!(fired, "the attack fired a projectile");
        assert_eq!(
            health(list, airfield),
            90.0,
            "the projectile detonated on the unreserved airfield"
        );
        assert_eq!(
            health(list, jet),
            100.0,
            "the plane behind the airfield was not the collision's victim"
        );
    });
}

#[test]
fn a_position_shot_does_not_skip_an_airfield_for_an_invalid_victim() {
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let (airfield, module) =
            build_airfield(list, ctx, theirs, b"Airfield", [300.0, 100.0, 0.0]);
        let jet = spawn(list, ctx, b"Fighter", theirs, [300.0, 100.0, 0.0]);
        park(list, airfield, module, jet);
        let attacker = spawn(list, ctx, b"Attacker", mine, [100.0, 100.0, 0.0]);
        // No victim object: `intendedVictimID` is INVALID_ID, for which
        // `hasReservedSpace` is false even though the plane holds a space.
        ai_attack_position(
            list,
            ctx,
            attacker,
            ai_module(list, attacker),
            [300.0, 100.0, 0.0],
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();

        let mut fired = false;
        for _ in 0..160 {
            update_objects(list, ctx).unwrap();
            fired |= shell(list, ctx, attacker).is_some();
            if health(list, airfield) < 100.0 {
                break;
            }
        }
        assert!(fired, "the position attack fired a projectile");
        assert_eq!(
            health(list, airfield),
            90.0,
            "an invalid intended victim does not reserve the airfield"
        );
        assert_eq!(health(list, jet), 100.0, "the plane was not the victim");
    });
}

#[test]
fn an_airfield_without_parking_space_follows_the_collide_mask() {
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let airfield = spawn(list, ctx, b"BareAirfield", theirs, [300.0, 100.0, 0.0]);
        let jet = spawn(list, ctx, b"Fighter", theirs, [300.0, 100.0, 0.0]);
        let attacker = spawn(list, ctx, b"Attacker", mine, [100.0, 100.0, 0.0]);
        attack_object(list, ctx, attacker, jet);

        let mut fired = false;
        for _ in 0..160 {
            update_objects(list, ctx).unwrap();
            fired |= shell(list, ctx, attacker).is_some();
            if health(list, airfield) < 100.0 {
                break;
            }
        }
        assert!(fired, "the attack fired a projectile");
        assert_eq!(
            health(list, airfield),
            90.0,
            "without a parking place the structure mask still collides"
        );
        assert_eq!(health(list, jet), 100.0);
    });
}

#[test]
fn a_non_airfield_structure_follows_the_collide_mask() {
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Bunker", theirs, [300.0, 100.0, 0.0]);
        let jet = spawn(list, ctx, b"Fighter", theirs, [300.0, 100.0, 0.0]);
        let attacker = spawn(list, ctx, b"Attacker", mine, [100.0, 100.0, 0.0]);
        attack_object(list, ctx, attacker, jet);

        let mut fired = false;
        for _ in 0..160 {
            update_objects(list, ctx).unwrap();
            fired |= shell(list, ctx, attacker).is_some();
            if health(list, bunker) < 100.0 {
                break;
            }
        }
        assert!(fired, "the attack fired a projectile");
        assert_eq!(
            health(list, bunker),
            90.0,
            "a plain structure still takes the structure collision"
        );
        assert_eq!(health(list, jet), 100.0);
    });
}
