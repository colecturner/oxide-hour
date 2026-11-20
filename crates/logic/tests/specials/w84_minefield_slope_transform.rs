// `GenerateMinefieldBehavior::placeMineAt` calls `mine->setPosition(&pt)`
// and `mine->setOrientation(orient)`, and a mine that is
// STICK_TO_TERRAIN_SLOPE takes its transform from `alignOnTerrain`: the z
// column is the terrain normal at the mine's position.  Assigning the
// orientation field directly (the retired implementation) leaves the mine
// upright.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::{GenerateMinefield, MinefieldGlobals};
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::properties::update_obj_values_from_map_properties;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionChina
  Side = China
  PlayableSide = Yes
End
Upgrade Upgrade_ChinaMines
  Type = OBJECT
End
Weapon TestMineBlast
  PrimaryDamage = 0.0
  DamageType = EXPLOSION
  DeathType = NORMAL
  ClipSize = 0
End
Object TestMine
  KindOf = STICK_TO_TERRAIN_SLOPE IMMOBILE MINE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = MinefieldBehavior ModuleTag_Mines
    DetonationWeapon = TestMineBlast
    NumVirtualMines = 8
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryHeight = 1.0
End
Object TestScootMine
  KindOf = STICK_TO_TERRAIN_SLOPE IMMOBILE MINE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = MinefieldBehavior ModuleTag_Mines
    DetonationWeapon = TestMineBlast
    NumVirtualMines = 8
    ScootFromStartingPointTime = 1000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryHeight = 1.0
End
Object TestScootLayer
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = GenerateMinefieldBehavior ModuleTag_Field
    TriggeredBy = Upgrade_ChinaMines
    MineName = TestScootMine
    SmartBorder = Yes
    AlwaysCircular = Yes
    Upgradable = Yes
    SkipIfThisMuchUnderStructure = 50%
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 30.0
  GeometryHeight = 10.0
End
Object TestLayer
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = GenerateMinefieldBehavior ModuleTag_Field
    TriggeredBy = Upgrade_ChinaMines
    MineName = TestMine
    SmartBorder = Yes
    AlwaysCircular = Yes
    Upgradable = Yes
    SkipIfThisMuchUnderStructure = 50%
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryHeight = 10.0
End
";

fn with_slope_game<F>(height_map: &WorldHeightMap, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, &WorldHeightMap),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Human"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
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
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();

    let terrain = Terrain::new(height_map, &[], false);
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
        frame: 2,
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
    f(&mut list, &mut ctx, height_map);
}

fn generate(list: &ObjectList, layer: usize) -> &GenerateMinefield {
    list.objects[layer]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::GenerateMinefield(g) => Some(&**g),
            _ => None,
        })
        .expect("a GenerateMinefieldBehavior")
}

fn grant_china_mines(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    layer: usize,
) -> std::io::Result<()> {
    let mut properties = Dict::default();
    let key = ctx.name_keys.name_to_key(b"objectGrantUpgrade0");
    properties.set(key, DictValue::AsciiString(b"Upgrade_ChinaMines".to_vec()));
    update_obj_values_from_map_properties(list, layer, &properties, ctx)
}

#[test]
fn a_generated_mine_keeps_the_slope_aligned_transform() {
    let mut height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    for y in 0..41 {
        for x in 0..41 {
            height_map.data[(y * 41 + x) as usize] = (x * 2) as u8;
        }
    }

    with_slope_game(&height_map, |list, ctx, map| {
        let template = ctx.things.find_index(b"TestLayer").expect("TestLayer");
        let team = ctx.players.players[1].default_team.unwrap();
        let layer = new_object(list, ctx, template, Some(team), 0).unwrap();
        set_position(list, ctx, layer, [100.0, 100.0, 0.0]).unwrap();
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();

        grant_china_mines(list, ctx, layer).unwrap();
        let mines = generate(list, layer).mine_list.clone();
        assert!(!mines.is_empty(), "the minefield placed no mines");

        for id in mines {
            let mine = &list.objects[list.find(id).expect("a generated mine")];
            let expected = oxide_hour_map::terrain_logic::ground_normal(
                Some(map),
                mine.position[0],
                mine.position[1],
            );
            let rotation = mine
                .rotation
                .expect("a STICK_TO_TERRAIN_SLOPE mine has an aligned rotation");
            let z = [rotation[0][2], rotation[1][2], rotation[2][2]];
            assert_eq!(
                z.map(f32::to_bits),
                expected.map(f32::to_bits),
                "mine {id} at {:?} is terrain-aligned",
                mine.position
            );
            assert_ne!(
                z.map(f32::to_bits),
                [0.0f32, 0.0, 1.0].map(f32::to_bits),
                "mine {id} is not left upright"
            );
        }
    });
}

/// `MinefieldBehavior::setScootParms` puts a scooting mine at its start with
/// `Thing::setPosition`, which aligns a STICK_TO_TERRAIN_SLOPE mine on the
/// slope there: on flat ground under its producer it is upright, even where
/// the point it scoots to is on a slope.
#[test]
fn a_scooting_mine_is_aligned_at_its_start() {
    let mut height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    // Flat to x = 120, a slope beyond.
    for y in 0..41 {
        for x in 12..41 {
            height_map.data[(y * 41 + x) as usize] = ((x - 12) * 4) as u8;
        }
    }

    with_slope_game(&height_map, |list, ctx, map| {
        let template = ctx
            .things
            .find_index(b"TestScootLayer")
            .expect("TestScootLayer");
        let team = ctx.players.players[1].default_team.unwrap();
        let layer = new_object(list, ctx, template, Some(team), 0).unwrap();
        set_position(list, ctx, layer, [80.0, 200.0, 0.0]).unwrap();
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();

        grant_china_mines(list, ctx, layer).unwrap();
        let mines = generate(list, layer).mine_list.clone();
        assert!(!mines.is_empty(), "the minefield placed no mines");
        for id in mines {
            let mine = &list.objects[list.find(id).expect("a generated mine")];
            assert_eq!(
                &mine.position[..2],
                &[80.0, 200.0],
                "mine {id} starts at its producer"
            );
            let rotation = mine.rotation.expect("an aligned rotation");
            let z = [rotation[0][2], rotation[1][2], rotation[2][2]];
            let expected = oxide_hour_map::terrain_logic::ground_normal(Some(map), 80.0, 200.0);
            assert_eq!(
                z.map(f32::to_bits),
                expected.map(f32::to_bits),
                "mine {id} is aligned where it starts"
            );
        }
    });
}
