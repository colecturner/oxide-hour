//! `outOfWeaponRangeObject` (AIStates.cpp:1140) checks the attack view only
//! for a victim that is not `isSignificantlyAboveTerrain`, and
//! `Object::calculateHeightAboveTerrain` (Object.cpp:2860) measures that
//! height from the victim's own layer (`getLayerHeight`). A tank driving on
//! a bridge deck is on the ground for this test, so a structure between an
//! immobile line-of-sight attacker and the tank blocks the shot, and the
//! attack ends. Retail's Gattling Cannon stops firing at a tank on a bridge
//! three frames before the port did in 00-31-22 (frame 9524).

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::{Bridge, BridgeInfo, Terrain};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// The first bridge layer (`LAYER_BRIDGE_1`, after `LAYER_GROUND`).
const BRIDGE_LAYER: u8 = 2;
/// The deck's height over the flat ground: far above the 0.64 that
/// `isSignificantlyAboveTerrain` allows under the stock gravity.
const DECK: f32 = 20.0;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  AttackUsesLineOfSight = Yes
End
Locomotor Treads
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Weapon CannonGun
  AttackRange = 350.0
  PrimaryDamage = 1.0
  DelayBetweenShots = 30
End
Object Cannon
  KindOf = STRUCTURE IMMOBILE CAN_ATTACK ATTACK_NEEDS_LINE_OF_SIGHT
  VisionRange = 400
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY CannonGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 8
End
Object Tank
  KindOf = VEHICLE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Treads
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 8
End
Object TallBlocker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 30
  GeometryHeight = 60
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
        set(b"playerIsHuman", DictValue::Bool(name == "Player_1"));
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
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let own = players.players[1].default_team.unwrap();
    let theirs = players.players[0].default_team.unwrap();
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
    f(&mut list, &mut ctx, own, theirs);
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn is_attacking(list: &ObjectList, object: usize) -> bool {
    match &list.objects[object].modules[ai_module(list, object)].state {
        ModuleState::Ai(ai) => ai
            .machine
            .as_ref()
            .is_some_and(|m| matches!(m.state, AiStateId::Attack(_))),
        _ => unreachable!("an AI module"),
    }
}

fn shots(list: &ObjectList, object: usize) -> u32 {
    list.objects[object]
        .weapon_set
        .weapons
        .iter()
        .flatten()
        .map(|weapon| weapon.last_fire_frame)
        .max()
        .unwrap_or(0)
}

/// A flat deck at [`DECK`] over x 350..450, y 280..320, on [`BRIDGE_LAYER`].
fn add_bridge(list: &mut ObjectList) {
    let mut bridge = Bridge::new(
        b"Deck".to_vec(),
        BridgeInfo {
            from: [350.0, 300.0, DECK],
            to: [450.0, 300.0, DECK],
            bridge_width: 40.0,
            from_left: [350.0, 280.0, DECK],
            from_right: [350.0, 320.0, DECK],
            to_left: [450.0, 280.0, DECK],
            to_right: [450.0, 320.0, DECK],
        },
    );
    bridge.layer = BRIDGE_LAYER;
    list.bridges.push(bridge);
}

/// A cannon at (100, 300) facing the tank at (400, 300, `DECK`), 300 away
/// inside its 350 range, with the tank on `layer`; a 60-tall structure at
/// (250, 300) between them when `blocked`. Returns whether the cannon
/// fired within 60 frames and whether it is still attacking.
fn cannon_against_tank(layer: u8, blocked: bool) -> (bool, bool) {
    let mut outcome = (false, false);
    with_game(|list, ctx, own, theirs| {
        add_bridge(list);
        let cannon = spawn(list, ctx, b"Cannon", own, [100.0, 300.0, 0.0]);
        if blocked {
            spawn(list, ctx, b"TallBlocker", own, [250.0, 300.0, 0.0]);
        }
        let tank = spawn(list, ctx, b"Tank", theirs, [400.0, 300.0, DECK]);
        list.objects[tank].layer = layer;
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        if blocked {
            let cell = list.pathfinder.cell(25, 30).expect("an on-map cell");
            assert_eq!(cell.kind, pathfind::CellType::Obstacle);
        }
        let module = ai_module(list, cannon);
        ai_attack_object_with_max_shots(
            list,
            ctx,
            cannon,
            module,
            tank,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        for _ in 0..60 {
            ctx.frame += 1;
            update_objects(list, ctx).unwrap();
        }
        outcome = (shots(list, cannon) > 0, is_attacking(list, cannon));
    });
    outcome
}

#[test]
fn a_tank_on_a_bridge_behind_a_structure_is_out_of_view() {
    let (fired, attacking) = cannon_against_tank(BRIDGE_LAYER, true);
    assert!(
        !fired,
        "the tank stands on its deck, so the structure blocks the shot"
    );
    assert!(
        !attacking,
        "an immobile attacker whose victim is out of view gives up"
    );
}

#[test]
fn a_tank_on_a_clear_bridge_is_shot() {
    let (fired, attacking) = cannon_against_tank(BRIDGE_LAYER, false);
    assert!(fired, "nothing blocks the view of the deck");
    assert!(attacking);
}

#[test]
fn a_victim_high_over_the_ground_layer_skips_the_view_check() {
    // The same height on the ground layer is significantly airborne: the
    // structure does not count while the tank is up there. (Its locomotor
    // then sets it down on the ground, behind the structure.)
    let (fired, _) = cannon_against_tank(iron_dunes_logic::object::LAYER_GROUND, true);
    assert!(fired, "a significantly airborne victim takes no view check");
}
