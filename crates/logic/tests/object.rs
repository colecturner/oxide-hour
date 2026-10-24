use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::object::{
    new_object, Helper, NewObjectContext, ObjectList, CONSTRUCTION_COMPLETE, LAYER_GROUND,
};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  ProductionVeterancyLevel = Tank VETERAN
End
Weapon Gun
End
Object Rock
  KindOf = SHRUBBERY
  Body = InactiveBody ModuleTag_Body
  End
End
Object Tank
  KindOf = SELECTABLE CAN_BE_REPULSED
  VisionRange = 150
  ExperienceRequired = 0 50 100 200
  OcclusionDelay = 1000
  WeaponSet
    Weapon = PRIMARY Gun
  End
  Body = ActiveBody ModuleTag_Body
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
  End
End
Object Unarmed
  VisionRange = 100
  ShroudClearingRange = 300
  WeaponSet
    Weapon = PRIMARY None
  End
End
Object Varied
  BuildVariations = Tank Missing Unarmed
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// A new game with a neutral player and `Player_1` (observing when
/// `observer`), both America.
fn new_game(observer: bool) -> Game {
    let mut data = GameData::default();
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
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    players.players[1].observer = observer;
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

#[test]
fn new_object_follows_the_original() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = |name: &[u8]| data.things.find_index(name).unwrap();
    let (rock, tank, unarmed) = (template(b"Rock"), template(b"Tank"), template(b"Unarmed"));
    let neutral = players.players[0].default_team.unwrap();
    let player = players.players[1].default_team.unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(0);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: true,
        frame: 7,
    };
    let a = new_object(&mut list, &mut ctx, rock, None, 0).unwrap();
    let b = new_object(&mut list, &mut ctx, tank, Some(player), 1 << 3).unwrap();
    let c = new_object(&mut list, &mut ctx, unarmed, Some(player), 0).unwrap();
    assert_eq!((a, b, c), (0, 1, 2));

    let rock = &list.objects[a];
    assert_eq!((rock.id, rock.team), (1, neutral));
    assert_eq!(rock.original_team_name, b"team");
    assert_eq!(rock.helpers, [Helper::SpecialModelCondition]);
    assert_eq!(rock.behavior_modules, [0]);
    assert_eq!((rock.layer, rock.status), (LAYER_GROUND, 0));
    assert_eq!(rock.construction_percent, CONSTRUCTION_COMPLETE);
    assert!(!rock.is_selectable && rock.is_receiving_difficulty_bonus);
    assert_eq!((rock.veterancy_level, rock.experience), (0, 0));
    // The default occlusion delay of three seconds.
    assert_eq!(rock.safe_occlusion_frame, 97);

    let tank = &list.objects[b];
    assert_eq!((tank.id, tank.team, tank.status), (2, player, 1 << 3));
    assert_eq!(tank.original_team_name, b"teamPlayer_1");
    assert_eq!(
        tank.helpers,
        [
            Helper::SpecialModelCondition,
            Helper::StatusDamage,
            Helper::SubdualDamage,
            Helper::Repulsor,
            Helper::Defection,
            Helper::WeaponStatus,
            Helper::FiringTracker,
            Helper::TempWeaponBonus,
        ]
    );
    assert_eq!(tank.behavior_modules, [0, 1]);
    assert!(tank.is_selectable);
    // The player produces tanks as veterans, with a veteran's minimum
    // experience.
    assert_eq!((tank.veterancy_level, tank.experience), (1, 50));
    // A shroud clearing range of -1 (the default) is the vision range.
    assert_eq!(
        (tank.vision_range, tank.shroud_clearing_range),
        (150.0, 150.0)
    );
    assert_eq!(tank.safe_occlusion_frame, 37);

    let unarmed = &list.objects[c];
    assert_eq!(unarmed.shroud_clearing_range, 300.0);
    // `Weapon = PRIMARY None` is no weapon.
    assert_eq!(
        unarmed.helpers,
        [
            Helper::SpecialModelCondition,
            Helper::StatusDamage,
            Helper::SubdualDamage,
            Helper::Defection,
        ]
    );

    assert_eq!(teams.teams[player].members, [2, 1]);
    assert_eq!(teams.teams[neutral].members, [0]);
    assert_eq!(list.find(2), Some(1));
    assert_eq!(list.find(4), None);
    let ids: Vec<_> = list.iter_list().map(|o| o.id).collect();
    assert_eq!(ids, [3, 2, 1]);
    assert_eq!(list.next_id, 4);
}

#[test]
fn build_variations_are_picked_with_the_logic_random_stream() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let varied = data.things.find_index(b"Varied").unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(42);
    let mut expected = random.clone();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
    };
    for _ in 0..20 {
        let index = new_object(&mut list, &mut ctx, varied, None, 0).unwrap();
        // A pick naming no template keeps the template asked for.
        let name: &[u8] = match expected.inclusive_i32(0, 2) {
            0 => b"Tank",
            1 => b"Varied",
            _ => b"Unarmed",
        };
        let made = &data.things.templates[list.objects[index].template];
        assert_eq!(made.name, name);
    }
    assert_eq!(random, expected);
}

#[test]
fn objects_of_an_inactive_player_are_neutral() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(true);
    let tank = data.things.find_index(b"Tank").unwrap();
    let neutral = players.players[0].default_team.unwrap();
    let player = players.players[1].default_team;
    let mut list = ObjectList::default();
    let mut random = Random::new(0);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
    };
    let index = new_object(&mut list, &mut ctx, tank, player, 0).unwrap();
    let object = &list.objects[index];
    assert_eq!(object.team, neutral);
    assert_eq!(object.original_team_name, b"team");
    // The level is the neutral player's, which has none for tanks.
    assert_eq!(object.veterancy_level, 0);
    assert!(!object.helpers.contains(&Helper::Repulsor));
}
