// `HelixContain::createPayload`'s `PayloadTemplateName`s, and the
// `RiderChangeContain::onContaining` cases a bike used to stop on: replacing
// its rider, a rider entry on an AI module derived from `AIUpdateInterface`,
// and marking a stealthed bike detected.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_enter;
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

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
Locomotor Wheels
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = Yes
  End
  Geometry = BOX
  GeometryMajorRadius = 40
  GeometryMinorRadius = 10
  GeometryHeight = 20
End
Object GI
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Helix
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 300
    InitialHealth = 300
  End
  Behavior = HelixContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = INFANTRY PORTABLE_STRUCTURE
    PayloadTemplateName = Cannon
    PayloadTemplateName = Cannon
    PayloadTemplateName = Missing
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 8
  GeometryHeight = 6
End
Object Cannon
  KindOf = PORTABLE_STRUCTURE
  TransportSlotCount = 2
  Body = StructureBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 6
  GeometryMinorRadius = 6
  GeometryHeight = 8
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
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Bike
  KindOf = VEHICLE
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
  Locomotor = SET_NORMAL Wheels
  Locomotor = SET_TAXIING Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 8
  GeometryHeight = 4
End
Object SpecialBike
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = RiderChangeContain ModuleTag_Contain
    Rider1 = Rifleman RIDER1 WEAPON_RIDER1 STATUS_RIDER1 BikeCommandSet SET_TAXIING
    Slots = 1
    InitialPayload = Rifleman 1
  End
  Behavior = DeployStyleAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Locomotor = SET_TAXIING Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 8
  GeometryHeight = 4
End
Object StealthBike
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = RiderChangeContain ModuleTag_Contain
    Rider1 = Rifleman RIDER1 WEAPON_RIDER1 STATUS_RIDER1 BikeCommandSet SET_TAXIING
    Slots = 1
    InitialPayload = Rifleman 1
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 3
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Locomotor = SET_TAXIING Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 8
  GeometryHeight = 4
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
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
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
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let mine = players.players[1].default_team.unwrap();
    let height_map = WorldHeightMap {
        width: 81,
        height: 81,
        data: vec![0; 81 * 81],
        boundaries: vec![(80, 80)],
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
        body: oxide_hour_logic::body::BodyGlobals::new(&data.global_data),
        minefield: oxide_hour_logic::minefield::MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, mine);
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

fn update(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).unwrap();
}

fn contained(list: &ObjectList, container: usize) -> Vec<usize> {
    for module in &list.objects[container].modules {
        if let ModuleState::Transport(contain) = &module.state {
            return contain.contained.clone();
        }
    }
    Vec::new()
}

/// Enters `rider` through its AI, as a player's order does.
fn enter(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, container: usize, rider: usize) {
    let module = pathfind::ai_module(list, rider).expect("the rider's AI");
    ai_enter(list, ctx, rider, module, container, CommandSource::Script).unwrap();
    for _ in 0..600 {
        pathfind::process_pathfind_queue(list, ctx, 0).unwrap();
        update(list, ctx);
        if list.objects[rider].contained_by == Some(container) {
            return;
        }
    }
    panic!("the rider did not enter");
}

fn initial_rider(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, bike: usize) -> usize {
    for _ in 0..5 {
        update(list, ctx);
        if let Some(&rider) = contained(list, bike).first() {
            return rider;
        }
    }
    panic!("the initial payload did not enter");
}

fn ai_current_locomotor_set(list: &ObjectList, object: usize) -> Option<usize> {
    for module in &list.objects[object].modules {
        if let ModuleState::Ai(ai) = &module.state {
            return ai.current_locomotor_set;
        }
    }
    None
}

#[test]
fn a_helix_makes_every_payload_template_it_can_hold() {
    with_game(|list, ctx, mine| {
        let helix = spawn(list, ctx, b"Helix", mine, [100.0, 100.0, 0.0]);
        // Two `PayloadTemplateName = Cannon` entries make two objects even
        // though only one fits; the unknown name is skipped.
        assert_eq!(list.objects.len(), 3);
        let transport = list.objects[helix]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Transport(contain) => Some(contain),
                _ => None,
            })
            .unwrap();
        assert!(transport.contained.is_empty());
        assert!(transport.load_sounds_enabled);
        assert!(transport.payload_created);
        let first = list.objects[helix + 1].id;
        assert_eq!(transport.portable_structure_id, Some(first));
        assert_eq!(list.objects[helix + 1].contained_by, Some(helix));
        // Too many slots for the second: made, but not put inside.
        assert_eq!(list.objects[helix + 2].contained_by, None);
    });
}

#[test]
fn a_bike_takes_a_new_rider_without_scuttling_or_killing_itself() {
    with_game(|list, ctx, mine| {
        let bike = spawn(list, ctx, b"Bike", mine, [100.0, 100.0, 0.0]);
        let old = initial_rider(list, ctx, bike);
        let new = spawn(list, ctx, b"Rifleman", mine, [90.0, 100.0, 0.0]);
        enter(list, ctx, bike, new);

        assert_eq!(contained(list, bike), vec![new]);
        assert_eq!(list.objects[old].contained_by, None);
        assert_eq!(list.objects[new].contained_by, Some(bike));
        assert_eq!(
            list.objects[bike].status & status_bit("UNSELECTABLE"),
            0,
            "a replaced rider must not scuttle the bike"
        );
        update(list, ctx);
        assert!(!list.objects[bike].effectively_dead);
    });
}

#[test]
fn a_bike_with_a_derived_ai_module_chooses_its_rider_locomotor_set() {
    with_game(|list, ctx, mine| {
        let bike = spawn(list, ctx, b"SpecialBike", mine, [100.0, 100.0, 0.0]);
        let rider = initial_rider(list, ctx, bike);
        assert_eq!(list.objects[rider].contained_by, Some(bike));
        // `DeployStyleAIUpdate` is not `AIUpdateModuleData` itself; the
        // base part is read from it and the rider's `SET_TAXIING` chosen.
        assert!(ai_current_locomotor_set(list, bike).is_some());
    });
}

#[test]
fn replacing_the_rider_of_a_stealthed_bike_marks_the_bike_detected() {
    with_game(|list, ctx, mine| {
        let bike = spawn(list, ctx, b"StealthBike", mine, [100.0, 100.0, 0.0]);
        let old = initial_rider(list, ctx, bike);
        for _ in 0..5 {
            update(list, ctx);
            if list.objects[bike].status & status_bit("STEALTHED") != 0 {
                break;
            }
        }
        assert_ne!(list.objects[bike].status & status_bit("STEALTHED"), 0);

        let expires = |list: &ObjectList| {
            list.objects[bike]
                .modules
                .iter()
                .find_map(|m| match m.state {
                    ModuleState::Stealth {
                        detection_expires_frame,
                        ..
                    } => Some(detection_expires_frame),
                    _ => None,
                })
                .expect("a stealth module")
        };
        let before = expires(list);
        let new = spawn(list, ctx, b"Rifleman", mine, [90.0, 100.0, 0.0]);
        enter(list, ctx, bike, new);
        assert_eq!(list.objects[old].contained_by, None);
        assert_eq!(list.objects[new].contained_by, Some(bike));
        // `StealthUpdate::markAsDetected()` with no frames: detected until
        // the frame it ran plus the stealth delay; the DETECTED bit itself
        // is the stealth update's to set later.
        assert!(
            expires(list) > before,
            "`StealthUpdate::markAsDetected` must run on the bike"
        );
    });
}

#[test]
fn a_rider_hands_its_level_to_the_bike_without_promotion_feedback() {
    use oxide_hour_logic::fx_events::FxEvent;
    let promoted = |list: &ObjectList, object: usize| {
        let id = list.objects[object].id;
        list.fx_events.iter().any(|e| {
            matches!(e, FxEvent::MiscSound { field: "UnitPromoted", object, .. } if *object == id)
        })
    };
    with_game(|list, ctx, mine| {
        let bike = spawn(list, ctx, b"Bike", mine, [100.0, 100.0, 0.0]);
        initial_rider(list, ctx, bike);
        let new = spawn(list, ctx, b"Rifleman", mine, [90.0, 100.0, 0.0]);
        // An ordinary level gain gives feedback.
        oxide_hour_logic::object::set_veterancy_level(list, new, 1, ctx).unwrap();
        assert!(promoted(list, new));
        list.fx_events.clear();
        // `RiderChangeContain::onContaining`'s `setVeterancyLevel(.., FALSE)`.
        enter(list, ctx, bike, new);
        assert_eq!(list.objects[bike].veterancy_level, 1);
        assert!(!promoted(list, bike), "a copied level must stay silent");
    });
}
