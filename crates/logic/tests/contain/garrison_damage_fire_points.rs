//! `GarrisonContain::loadGarrisonPoints` caches the fire points of every
//! damage condition at once. It switches the drawable's flags through
//! garrisoned pristine, damaged and really damaged
//! (`reference/community-GarrisonContain.cpp:1307-1400`), so the pristine
//! points come from the garrisoned pristine art even while the building is
//! damaged. The port left the body's damage condition set under each switch:
//! a building garrisoned while damaged had its damaged points for every
//! condition. In Golden, TallTower02 was repaired out of damage at 103013;
//! retail's next aim put its tunnel defender on a pristine point (the
//! tower's center), while the port kept it on a damaged one.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_enter;
use oxide_hour_logic::art::ArtLibrary;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::cell::RefCell;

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
Object GI
  TransportSlotCount = 1
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = No
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Scale = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 90.0
  End
  Draw = W3DModelDraw ModuleTag_Draw
    DefaultConditionState
      Model = BUNKER
    End
    ConditionState = DAMAGED
      Model = BUNKER_D
    End
    ConditionState = GARRISONED
      Model = BUNKER_G
    End
    ConditionState = DAMAGED GARRISONED
      Model = BUNKER_GD
    End
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 4
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
";

/// The garrisoned pristine art's fire points, and the garrisoned damaged
/// art's; the ungarrisoned arts have others again.
const PRISTINE: [[f32; 3]; 2] = [[30.0, 0.0, 0.0], [-30.0, 0.0, 0.0]];
const DAMAGED: [[f32; 3]; 2] = [[0.0, 30.0, 5.0], [0.0, -30.0, 5.0]];
const UNGARRISONED: [[f32; 3]; 2] = [[10.0, 10.0, 1.0], [-10.0, -10.0, 1.0]];

fn w3d(model: &str, points: &[[f32; 3]]) -> Vec<u8> {
    fn chunk(id: u32, sub: bool, data: &[u8]) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        out.extend((data.len() as u32 | if sub { 0x8000_0000 } else { 0 }).to_le_bytes());
        out.extend(data);
        out
    }
    fn name(s: &str, len: usize) -> Vec<u8> {
        let mut out = s.as_bytes().to_vec();
        out.resize(len, 0);
        out
    }
    let floats = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    let pivot = |n: &str, parent: u32, t: [f32; 3]| {
        let mut out = name(n, 16);
        out.extend(parent.to_le_bytes());
        out.extend(floats(&t));
        out.extend(floats(&[0.0; 3]));
        out.extend(floats(&[0.0, 0.0, 0.0, 1.0]));
        out
    };
    let mut pivots = vec![pivot("ROOTTRANSFORM", u32::MAX, [0.0; 3])];
    for (i, &t) in points.iter().enumerate() {
        pivots.push(pivot(&format!("FIREPOINT{:02}", i + 1), 0, t));
    }
    let mut header = (4u32 << 16).to_le_bytes().to_vec();
    header.extend(name(model, 16));
    header.extend((pivots.len() as u32).to_le_bytes());
    header.extend(floats(&[0.0; 3]));
    let mut tree = chunk(0x101, false, &header);
    tree.extend(chunk(0x102, false, &pivots.concat()));
    let mut file = chunk(0x100, true, &tree);
    let mut header = (1u32 << 16).to_le_bytes().to_vec();
    header.extend(0u32.to_le_bytes());
    header.extend(name(model, 16));
    header.extend(name(model, 16));
    file.extend(chunk(0x700, true, &chunk(0x701, false, &header)));
    file
}

fn bunker_art() -> RefCell<ArtLibrary> {
    let models = [
        ("BUNKER", w3d("BUNKER", &UNGARRISONED)),
        ("BUNKER_D", w3d("BUNKER_D", &UNGARRISONED)),
        ("BUNKER_G", w3d("BUNKER_G", &PRISTINE)),
        ("BUNKER_GD", w3d("BUNKER_GD", &DAMAGED)),
    ];
    let mut art = ArtLibrary::new(move |name| {
        Ok(models.iter().find_map(|(model, data)| {
            name.eq_ignore_ascii_case(format!("Art\\W3D\\{model}.w3d").as_bytes())
                .then(|| data.clone())
        }))
    });
    art.standard_public_bones = vec![b"FirePoint".to_vec()];
    RefCell::new(art)
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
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
    let art = bunker_art();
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
    let team = players.players[1].default_team.unwrap();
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
        art: Some(&art),
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, team);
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

#[test]
fn a_damaged_garrison_caches_its_pristine_fire_points_from_the_pristine_art() {
    with_game(|list, ctx, team| {
        let center = [100.0, 100.0, 0.0];
        let bunker = spawn(list, ctx, b"Bunker", team, center);
        let damaged = list.objects[bunker]
            .modules
            .iter()
            .any(|m| matches!(&m.state, ModuleState::ActiveBody(body) if body.damage_state == 1));
        assert!(damaged, "the bunker starts damaged");
        let gi = spawn(list, ctx, b"GI", team, [125.0, 100.0, 0.0]);
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        let module = pathfind::ai_module(list, gi).unwrap();
        ai_enter(list, ctx, gi, module, bunker, CommandSource::Script).unwrap();
        let mut points = None;
        for _ in 0..600 {
            update_objects(list, ctx).unwrap();
            points = list.objects[bunker]
                .modules
                .iter()
                .find_map(|m| match &m.state {
                    ModuleState::Garrison(state) => state.points.as_deref().cloned(),
                    _ => None,
                });
            if points.is_some() {
                break;
            }
        }
        let points = points.expect("the garrison never loaded its fire points");
        let at = |p: [f32; 3]| [center[0] + p[0], center[1] + p[1], center[2] + p[2]];
        for (condition, expected) in [(0, PRISTINE), (1, DAMAGED)] {
            for (i, &p) in expected.iter().enumerate() {
                let got = points.positions[condition][i];
                assert!(
                    got.iter().zip(at(p)).all(|(a, b)| (a - b).abs() < 1e-3),
                    "condition {condition} point {i} is {got:?}, not {:?}",
                    at(p)
                );
            }
        }
    });
}
