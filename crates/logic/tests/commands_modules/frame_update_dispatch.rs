//! `EMPUpdate` through the real INI, object lifecycle and frame loop. The
//! original is `reference/ea-EMPUpdate.cpp`.
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::SidesList;

/// `DISABLED_EMP`.
const DISABLED_EMP: usize = 2;
/// `LOGICFRAMES_PER_SECOND`.
const LOGICFRAMES_PER_SECOND: u32 = 30;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object EmpPulse
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = EMPUpdate ModuleTag_EMP
    Lifetime = 500
    StartFadeTime = 300
    DisabledDuration = 5000
    EffectRadius = 10
    TargetScaleMin = 6
    TargetScaleMax = 7
    DoesNotAffectMyOwnBuildings = Yes
  End
  Geometry = SPHERE
  GeometryMajorRadius = 2
End
Object EnemyVehicle
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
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
    let height_map = WorldHeightMap {
        width: 100,
        height: 100,
        data: vec![16; 100 * 100],
        boundaries: vec![(99, 99)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    list.partition.init(&data.global_data, Some(&terrain));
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
    f(&mut list, &mut ctx);
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8]) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, None, 0).unwrap();
    set_position(list, ctx, object, [100.0, 100.0, 0.0]).unwrap();
    object
}

#[test]
fn an_emp_pulse_updates_disables_and_dies_through_the_frame_loop() {
    with_game(|list, ctx| {
        let pulse = spawn(list, ctx, b"EmpPulse");
        let id = list.objects[pulse].id;
        let vehicle = spawn(list, ctx, b"EnemyVehicle");
        set_position(list, ctx, vehicle, [105.0, 100.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();

        // The retail pulse: 500 ms life (15 frames), 300 ms start fade
        // (9 frames), a 5000 ms disable (150 frames) and a 10 unit radius.
        for _ in 0..(4 * LOGICFRAMES_PER_SECOND) {
            if let Some(object) = list.find(id) {
                if list.objects[object].effectively_dead {
                    break;
                }
            } else {
                break;
            }
            update_objects(list, ctx).unwrap();
        }
        // The start-fade frame disabled the vehicle until 9 + 150.
        assert_eq!(
            list.objects[vehicle].disabled_till_frame[DISABLED_EMP],
            9 + 5 * LOGICFRAMES_PER_SECOND
        );
        assert_ne!(list.objects[vehicle].disabled_mask & (1 << DISABLED_EMP), 0);
        // The life ended and killed the pulse.
        assert!(list
            .find(id)
            .is_none_or(|object| list.objects[object].effectively_dead));
    });
}
