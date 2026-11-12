//! `ObjectWeaponStatusHelper` runs `adjustModelConditionForWeaponStatus`
//! every frame in the final phase (`ea-ObjectWeaponStatusHelper.h:77-81`),
//! so an armed container's art goes from `FIRING_A` on the frame it shoots
//! to `BETWEEN_FIRING_SHOTS_A` on the next; `OpenContain::update` sees the
//! change and redeploys its riders (`ea-OpenContain.cpp:1180-1192`). The
//! port skipped the helper, so the art kept `FIRING_A` until the next shot
//! and the riders stayed put. In 18-13-02 an Avenger firing its laser every
//! other frame moved its rider at 19872 in retail but not in the port.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::chase::ai_attack_position;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// An armed transport carrying a rifleman, with a gun that shoots once in a
/// long while. With no art it has no fire points, so a redeploy puts the
/// rider at its position.
const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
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
  DelayBetweenShots = 3000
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
Object Crawler
  KindOf = VEHICLE
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Gun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = INFANTRY
    InitialPayload = Rifleman 1
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true)] {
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
        frame: 1,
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
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn contained(list: &ObjectList, container: usize) -> Vec<usize> {
    list.objects[container]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Transport(contain) => Some(contain.contained.clone()),
            _ => None,
        })
        .expect("a transport")
}

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).unwrap();
}

fn last_shot(list: &ObjectList, object: usize) -> u32 {
    list.objects[object].weapon_set.weapons[0]
        .as_ref()
        .expect("a gun")
        .last_fire_frame
}

#[test]
fn an_armed_transport_redeploys_its_rider_after_it_fires() {
    with_game(|list, ctx| {
        let template = ctx.things.find_index(b"Crawler").expect("a template");
        let team = ctx.players.players[1].default_team;
        let crawler = new_object(list, ctx, template, team, 0).unwrap();
        set_position(list, ctx, crawler, [200.0, 200.0, 0.0]).unwrap();
        for _ in 0..3 {
            step(list, ctx);
        }
        let riders = contained(list, crawler);
        assert_eq!(riders.len(), 1);
        let rider = riders[0];
        // Straight ahead and in range: it neither moves nor turns to shoot.
        let module = ai_module(list, crawler);
        ai_attack_position(
            list,
            ctx,
            crawler,
            module,
            [250.0, 200.0, 0.0],
            1,
            CommandSource::Script,
        )
        .unwrap();
        for _ in 0..60 {
            step(list, ctx);
            if last_shot(list, crawler) != 0 {
                break;
            }
        }
        let shot = last_shot(list, crawler);
        assert_ne!(shot, 0, "the transport fired");
        let at = list.objects[crawler].position;
        // The frame after the shot sees the `FIRING_A` the shot set.
        step(list, ctx);
        assert_eq!(ctx.frame, shot + 2);

        // Nothing moves a rider inside but a redeploy. That frame's helper
        // took the art out of `FIRING_A` (its one shot done, the attack is
        // over), and the transport's next update puts the rider back.
        set_position(list, ctx, rider, [300.0, 300.0, 0.0]).unwrap();
        step(list, ctx);
        assert_eq!(last_shot(list, crawler), shot, "it fired only once");
        assert_eq!(list.objects[crawler].position, at, "it stayed put");
        assert_eq!(list.objects[crawler].module_conditions, 0);
        let pos = list.objects[rider].position;
        assert_eq!((pos[0], pos[1]), (at[0], at[1]));
    });
}
