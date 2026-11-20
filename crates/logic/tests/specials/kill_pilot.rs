// `DAMAGE_KILLPILOT`: a vehicle loses its pilot, not its health. A combat
// bike is scuttled by evacuating its rider, or destroyed with it while
// moving; any other vehicle is disabled and handed to the neutral player
// without veterancy. A carbomb blows itself up instead.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::moving::ai_move_to_position;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::{attempt_damage, health, BodyGlobals, DamageInfo};
use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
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
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Weapon Gun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DamageType = SMALL_ARMS
  DeathType = NORMAL
End
Object Tank
  KindOf = VEHICLE
  IsTrainable = Yes
  ExperienceRequired = 0 100 200 400
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8
  GeometryHeight = 6
End
Object Carbomb
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Conditions = CARBOMB
    Weapon = PRIMARY Gun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8
  GeometryHeight = 6
End
Object Bike
  KindOf = VEHICLE
  IsTrainable = Yes
  ExperienceRequired = 0 100 200 400
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = RiderChangeContain ModuleTag_Contain
    Rider1 = Rifleman RIDER1 WEAPON_RIDER1 STATUS_RIDER1 BikeCommandSet SET_TAXIING
    Slots = 1
    InitialPayload = Rifleman 1
    ScuttleDelay = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Locomotor = SET_TAXIING Legs
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8
  GeometryHeight = 4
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
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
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
        minefield: iron_dunes_logic::minefield::MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, computer);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap()
}

fn damage_type(name: &str) -> usize {
    DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a damage type")
}

fn death_type(name: &str) -> usize {
    DEATH_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a death type")
}

fn kill_pilot_info() -> DamageInfo {
    DamageInfo {
        damage_type: damage_type("KILL_PILOT"),
        death_type: death_type("NORMAL"),
        source: None,
        amount: 1.0,
        kill: false,
        status_type: 0,
    }
}

fn contained_riders(list: &ObjectList, bike: usize) -> Vec<usize> {
    list.objects[bike]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Transport(contain) => Some(contain.contained.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ai_is_idle(list: &ObjectList, object: usize) -> bool {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => {
            ai.is_idle()
                && ai
                    .machine
                    .as_ref()
                    .is_none_or(|m| m.state == AiStateId::Idle)
        }
        _ => false,
    }
}

#[test]
fn killing_a_regular_vehicles_pilot_disables_it_and_makes_it_neutral() {
    with_game(|list, ctx, human, computer| {
        let _ = (human, computer);
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let neutral = ctx.players.players[0].default_team.unwrap();
        let tank = spawn(list, ctx, b"Tank", computer_team);
        list.objects[tank].veterancy_level = 2;

        attempt_damage(list, ctx, tank, &kill_pilot_info()).unwrap();

        // No health is lost, but the pilot is gone: unmanned, idle, and
        // owned by no player.
        assert_eq!(health(&list.objects[tank]), 100.0);
        assert_ne!(list.objects[tank].disabled_mask & (1 << 5), 0);
        assert_eq!(list.objects[tank].team, neutral);
        assert_eq!(list.objects[tank].veterancy_level, 0);
        assert!(ai_is_idle(list, tank));
        assert!(!list.objects[tank].effectively_dead);
    });
}

#[test]
fn killing_a_regular_vehicles_pilot_clears_partial_experience_at_level_zero() {
    with_game(|list, ctx, human, computer| {
        let _ = (human, computer);
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let tank = spawn(list, ctx, b"Tank", computer_team);
        // 50 points is below the 100 the second level needs, so the vehicle
        // stays at level 0 with partial experience before the snipe.
        assert_eq!(list.objects[tank].veterancy_level, 0);
        list.objects[tank].experience = 50;

        attempt_damage(list, ctx, tank, &kill_pilot_info()).unwrap();

        // `ExperienceTracker::setExperienceAndLevel(0, FALSE)` zeroes the
        // points unconditionally, not only when the level changes.
        assert_eq!(list.objects[tank].veterancy_level, 0);
        assert_eq!(list.objects[tank].experience, 0);
    });
}

#[test]
fn a_stationary_bike_is_scuttled_by_evacuating_and_killing_its_rider() {
    with_game(|list, ctx, human, computer| {
        let _ = human;
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let bike = spawn(list, ctx, b"Bike", computer_team);
        for _ in 0..3 {
            iron_dunes_logic::frame::update_objects(list, ctx).unwrap();
        }
        let riders = contained_riders(list, bike);
        assert_eq!(riders.len(), 1);
        let rider = riders[0];
        assert_eq!(list.objects[rider].contained_by, Some(bike));

        attempt_damage(list, ctx, bike, &kill_pilot_info()).unwrap();

        // `RiderChangeContain::onRemoving` scuttles the riderless bike; the
        // rider itself is then killed. The damage did not destroy the bike.
        assert!(contained_riders(list, bike).is_empty());
        assert_eq!(list.objects[rider].contained_by, None);
        assert!(list.objects[rider].effectively_dead);
        assert!(!list.objects[bike].effectively_dead);
        assert_ne!(
            list.objects[bike].status & iron_dunes_logic::death::status_bit("UNSELECTABLE"),
            0
        );
        assert_ne!(
            list.objects[bike].status & iron_dunes_logic::death::status_bit("IMMOBILE"),
            0
        );
    });
}

/// Crafted batch 8 m2-long-armored-3v3 frame 7201: a worker walking to
/// take over a combat bike gives up when the bike's rider is evacuated,
/// as `RiderChangeContain::isValidContainerFor` turns every rider away
/// once `m_scuttledOnFrame` is set ("Scuttled... too late!"). Before the
/// scuttle a second rider may enter (capacity is not checked).
#[test]
fn a_scuttled_bike_takes_no_new_rider() {
    with_game(|list, ctx, human, computer| {
        let _ = human;
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let bike = spawn(list, ctx, b"Bike", computer_team);
        let walker = spawn(list, ctx, b"Rifleman", computer_team);
        for _ in 0..3 {
            iron_dunes_logic::frame::update_objects(list, ctx).unwrap();
        }
        let riders = contained_riders(list, bike);
        assert_eq!(riders.len(), 1);
        let can_enter = |list: &ObjectList, ctx: &NewObjectContext<'_>| {
            iron_dunes_logic::ai::guard::can_enter_object(
                list,
                ctx,
                walker,
                bike,
                CommandSource::Ai,
                true,
            )
            .unwrap()
        };
        assert!(can_enter(list, ctx));

        attempt_damage(list, ctx, bike, &kill_pilot_info()).unwrap();

        assert!(!list.objects[bike].effectively_dead);
        assert!(!can_enter(list, ctx));
    });
}

#[test]
fn a_moving_bike_is_destroyed_with_its_rider_aboard() {
    with_game(|list, ctx, human, computer| {
        let _ = human;
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let bike = spawn(list, ctx, b"Bike", computer_team);
        for _ in 0..3 {
            iron_dunes_logic::frame::update_objects(list, ctx).unwrap();
        }
        let riders = contained_riders(list, bike);
        assert_eq!(riders.len(), 1);
        let rider = riders[0];
        let module = ai_module(list, bike);
        ai_move_to_position(
            list,
            ctx,
            bike,
            module,
            [300.0, 300.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        assert!(match &list.objects[bike].modules[module].state {
            ModuleState::Ai(ai) => ai.is_moving(),
            _ => false,
        });
        assert_eq!(list.objects[rider].contained_by, Some(bike));

        attempt_damage(list, ctx, bike, &kill_pilot_info()).unwrap();

        assert!(list.objects[bike].effectively_dead);
        assert_eq!(list.objects[rider].contained_by, None);
        assert_ne!(
            list.objects[rider].status & iron_dunes_logic::object::OBJECT_STATUS_DESTROYED,
            0
        );
    });
}

#[test]
fn a_carbomb_blows_itself_up_when_its_pilot_is_killed() {
    with_game(|list, ctx, human, computer| {
        let _ = (human, computer);
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let carbomb = spawn(list, ctx, b"Carbomb", computer_team);

        attempt_damage(list, ctx, carbomb, &kill_pilot_info()).unwrap();

        assert_ne!(list.objects[carbomb].disabled_mask & (1 << 5), 0);
        assert!(list.objects[carbomb].effectively_dead);
    });
}

/// `DAMAGE_STATUS` hands its duration to the status damage helper
/// (reference/ea-ActiveBody.cpp:484-492) and takes no health.
#[test]
fn status_damage_takes_no_health() {
    with_game(|list, ctx, human, computer| {
        let _ = (human, computer);
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let tank = spawn(list, ctx, b"Tank", computer_team);
        let info = DamageInfo {
            damage_type: damage_type("STATUS"),
            death_type: death_type("NORMAL"),
            source: None,
            amount: 1.0,
            kill: false,
            status_type: 0,
        };

        attempt_damage(list, ctx, tank, &info).expect("status damage is ported");
        assert_eq!(health(&list.objects[tank]), 100.0);
    });
}
